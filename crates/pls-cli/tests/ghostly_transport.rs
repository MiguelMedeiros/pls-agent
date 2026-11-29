//! End-to-end integration tests for `--via ghostly` WISP 208 Taproot escrow:
//! 3-party Buyer + Seller + Arbitrator negotiation, roleBindSig verification,
//! tampered-address defense, human-in-the-loop `--owner-chat` WISP 406 buttons,
//! 0-conf -> 1-conf Esplora watcher transitions, 2-of-2 cooperative release,
//! and 2-of-3 disputed arbitrator split over a fake `ghostly` CLI script and
//! local mock Esplora HTTP server.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;

use bitcoin::consensus::Decodable;
use bitcoin::{Address, Network, Transaction};
use serde_json::{json, Value};

#[derive(Clone, Debug)]
struct MockUtxo {
    txid: String,
    vout: u32,
    value: u64,
    confirmed: bool,
    block_height: Option<u32>,
}

#[derive(Default)]
struct MockChain {
    tip_height: u32,
    utxos_by_address: HashMap<String, Vec<MockUtxo>>,
    spent_outpoints: HashMap<(String, u32), String>,
    broadcast_txs: Vec<Transaction>,
}

struct MockEsplora {
    url: String,
    state: Arc<Mutex<MockChain>>,
    stop: Arc<AtomicBool>,
}

impl Drop for MockEsplora {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.url.trim_start_matches("http://"));
    }
}

impl MockEsplora {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock esplora");
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(MockChain {
            tip_height: 100,
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let st_clone = Arc::clone(&state);
        let stop_clone = Arc::clone(&stop);

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if stop_clone.load(Ordering::SeqCst) {
                    break;
                }
                let st = Arc::clone(&st_clone);
                thread::spawn(move || handle_http(stream, st));
            }
        });

        Self {
            url: format!("http://{addr}"),
            state,
            stop,
        }
    }

    fn fund_address(&self, address: &str, txid: &str, vout: u32, sats: u64, confirmed: bool) {
        let mut st = self.state.lock().unwrap();
        let bh = confirmed.then_some(st.tip_height);
        st.utxos_by_address
            .entry(address.to_string())
            .or_default()
            .push(MockUtxo {
                txid: txid.to_string(),
                vout,
                value: sats,
                confirmed,
                block_height: bh,
            });
    }

    fn mine_block(&self) {
        let mut st = self.state.lock().unwrap();
        st.tip_height += 1;
        let h = st.tip_height;
        for list in st.utxos_by_address.values_mut() {
            for u in list {
                if !u.confirmed {
                    u.confirmed = true;
                    u.block_height = Some(h);
                }
            }
        }
    }
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if (s.len() & 1) != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

fn handle_http(mut stream: std::net::TcpStream, state: Arc<Mutex<MockChain>>) {
    let mut buf = vec![0u8; 65_536];
    let Ok(n) = stream.read(&mut buf) else {
        return;
    };
    if n == 0 {
        return;
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.lines();
    let Some(first) = lines.next() else {
        return;
    };
    let parts: Vec<&str> = first.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let (method, path) = (parts[0], parts[1]);
    let body = req
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .unwrap_or_default();

    let (status, content_type, resp_body) = match (method, path) {
        ("GET", "/blocks/tip/height") => {
            let h = state.lock().unwrap().tip_height;
            ("200 OK", "text/plain", h.to_string())
        }
        ("GET", "/fee-estimates") => (
            "200 OK",
            "application/json",
            r#"{"1":2.0,"6":2.0}"#.to_string(),
        ),
        ("GET", p) if p.starts_with("/address/") && p.ends_with("/utxo") => {
            let addr = p.trim_start_matches("/address/").trim_end_matches("/utxo");
            let st = state.lock().unwrap();
            let list: Vec<Value> = st
                .utxos_by_address
                .get(addr)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|u| !st.spent_outpoints.contains_key(&(u.txid.clone(), u.vout)))
                .map(|u| {
                    json!({
                        "txid": u.txid,
                        "vout": u.vout,
                        "value": u.value,
                        "status": {
                            "confirmed": u.confirmed,
                            "block_height": u.block_height,
                        }
                    })
                })
                .collect();
            (
                "200 OK",
                "application/json",
                serde_json::to_string(&list).unwrap(),
            )
        }
        ("GET", p) if p.starts_with("/tx/") && p.contains("/outspend/") => {
            let rest = p.trim_start_matches("/tx/");
            let (txid, vout_str) = rest.split_once("/outspend/").unwrap_or(("", "0"));
            let vout: u32 = vout_str.parse().unwrap_or(0);
            let st = state.lock().unwrap();
            let resp = match st.spent_outpoints.get(&(txid.to_string(), vout)) {
                Some(spending_txid) => json!({ "spent": true, "txid": spending_txid }),
                None => json!({ "spent": false }),
            };
            ("200 OK", "application/json", resp.to_string())
        }
        ("POST", "/tx") => {
            if let Some(raw) = decode_hex(body) {
                if let Ok(tx) = Transaction::consensus_decode(&mut raw.as_slice()) {
                    let txid = tx.compute_txid().to_string();
                    let mut st = state.lock().unwrap();
                    for inp in &tx.input {
                        st.spent_outpoints.insert(
                            (
                                inp.previous_output.txid.to_string(),
                                inp.previous_output.vout,
                            ),
                            txid.clone(),
                        );
                    }
                    for (vout, out) in tx.output.iter().enumerate() {
                        if let Ok(addr) = Address::from_script(&out.script_pubkey, Network::Signet)
                        {
                            st.utxos_by_address
                                .entry(addr.to_string())
                                .or_default()
                                .push(MockUtxo {
                                    txid: txid.clone(),
                                    vout: vout as u32,
                                    value: out.value.to_sat(),
                                    confirmed: false,
                                    block_height: None,
                                });
                        }
                    }
                    st.broadcast_txs.push(tx);
                    ("200 OK", "text/plain", txid)
                } else {
                    ("400 Bad Request", "text/plain", "invalid tx".into())
                }
            } else {
                ("400 Bad Request", "text/plain", "not hex".into())
            }
        }
        _ => ("404 Not Found", "text/plain", "not found".into()),
    };

    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
        resp_body.len()
    );
    let _ = stream.write_all(reply.as_bytes());
}

struct TestRig {
    dir: PathBuf,
    pls_bin: PathBuf,
    ghostly_script: PathBuf,
    ghostly_home: PathBuf,
    esplora: MockEsplora,
}

impl Drop for TestRig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl TestRig {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "pls-ghostly-test-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let pls_bin = PathBuf::from(env!("CARGO_BIN_EXE_pls"));
        let ghostly_home = dir.join("ghostly-home");
        fs::create_dir_all(&ghostly_home).unwrap();

        let ghostly_script = dir.join("fake-ghostly.sh");
        let log_file = dir.join("ghostly-calls.log");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nexec \"{}\" __mock-ghostly \"$@\"\n",
            log_file.display(),
            pls_bin.display()
        );
        fs::write(&ghostly_script, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&ghostly_script, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let rig = Self {
            dir,
            pls_bin,
            ghostly_script,
            ghostly_home,
            esplora: MockEsplora::start(),
        };
        for who in ["you", "ana", "leo"] {
            let out = rig.pls(who, &["keys", "init"]);
            assert_eq!(out["ok"], true, "keys init {who}: {out}");
        }
        rig
    }

    fn home_of(&self, who: &str) -> PathBuf {
        self.dir.join(format!("pls-{who}"))
    }

    fn pls_raw(&self, who: &str, extra_args: &[&str]) -> (bool, Value) {
        let out = Command::new(&self.pls_bin)
            .arg("--json")
            .arg("--home")
            .arg(self.home_of(who))
            .arg("--via")
            .arg("ghostly")
            .arg("--ghostly-bin")
            .arg(&self.ghostly_script)
            .arg("--ghostly-profile")
            .arg(who)
            .arg("--ghostly-home")
            .arg(&self.ghostly_home)
            .arg("--esplora")
            .arg(&self.esplora.url)
            .args(extra_args)
            .output()
            .expect("run pls");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let parsed: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|e| {
            panic!(
                "invalid JSON from pls {:?}: {e}\nstdout: {stdout}\nstderr: {}",
                extra_args,
                String::from_utf8_lossy(&out.stderr)
            )
        });
        (out.status.success(), parsed)
    }

    fn pls(&self, who: &str, extra_args: &[&str]) -> Value {
        let (ok, val) = self.pls_raw(who, extra_args);
        assert!(ok, "pls {:?} failed: {val}", extra_args);
        val
    }

    fn ghostly_call(&self, who: &str, args: &[&str]) -> Value {
        let out = Command::new(&self.ghostly_script)
            .arg("--profile")
            .arg(who)
            .arg("--home")
            .arg(&self.ghostly_home)
            .args(args)
            .output()
            .expect("run fake ghostly");
        assert!(
            out.status.success(),
            "fake ghostly {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stdout)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn write_file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.dir.join(name);
        fs::write(&p, bytes).unwrap();
        p
    }
}

#[test]
fn happy_three_party_release_and_owner_wisp406_approval_lifecycle() {
    let rig = TestRig::new("happy");
    let deal = rig.write_file(
        "deal.txt",
        b"Deliver WISP 208 Rust adapter and tests within 24h for 50,000 test sats.\n",
    );
    let delivery = rig.write_file("patch.diff", b"+verified taproot witness\n");

    let buyer_wallet = rig.pls("you", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    let seller_wallet = rig.pls("ana", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    rig.esplora
        .fund_address(&buyer_wallet, &"aa".repeat(32), 0, 100_000, true);

    // 1. Buyer proposes escrow in Ghostly 3-party group `grp_practice`.
    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "WISP 208 Rust Adapter",
            "--amount",
            "50000",
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap().to_string();
    let card_msg_id = prop["card_msg_id"].as_str().unwrap().to_string();
    assert_eq!(prop["state"], "proposed");
    assert!(prop["card"]["address"].is_null());

    // 2. Seller and Arbitrator press WISP 406 Join buttons and bind + sign their roles.
    rig.ghostly_call(
        "ana",
        &[
            "button",
            "press",
            "grp_practice",
            &card_msg_id,
            "join_seller",
        ],
    );
    rig.pls(
        "ana",
        &[
            "--chat",
            "grp_practice",
            "join",
            "--escrow",
            &escrow_id,
            "--role",
            "seller",
            "--document",
            deal.to_str().unwrap(),
        ],
    );

    rig.ghostly_call(
        "leo",
        &[
            "button",
            "press",
            "grp_practice",
            &card_msg_id,
            "join_arbitrator",
        ],
    );
    rig.pls(
        "leo",
        &[
            "--chat",
            "grp_practice",
            "join",
            "--escrow",
            &escrow_id,
            "--role",
            "arbitrator",
            "--document",
            deal.to_str().unwrap(),
        ],
    );

    // Seller finalizes her 3-party contractSig; Buyer watches and auto-completes Buyer's contractSig!
    rig.pls(
        "ana",
        &[
            "--chat",
            "grp_practice",
            "join",
            "--escrow",
            &escrow_id,
            "--role",
            "seller",
            "--document",
            deal.to_str().unwrap(),
        ],
    );
    let joined = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "watch",
            "--escrow",
            &escrow_id,
            "--until",
            "joined",
            "--timeout",
            "5",
        ],
    );
    assert_eq!(joined["state"], "joined");
    let safe_addr = joined["recomputed_address"].as_str().unwrap().to_string();
    assert!(safe_addr.starts_with("tb1p"));
    assert_eq!(joined["card"]["address"], safe_addr);
    assert_eq!(joined["button_presses"].as_array().unwrap().len(), 2);

    // 3. Human-in-the-loop `--owner-chat` gate:
    //    First call with `--approval-timeout 0` must hold in `pending_owner_approval` without broadcasting!
    let pending = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "--owner-chat",
            "chat_owner_miguel",
            "--approval-timeout",
            "0",
            "fund",
            "--escrow",
            &escrow_id,
        ],
    );
    assert_eq!(pending["status"], "pending_owner_approval");
    assert_eq!(pending["broadcast"], false);
    assert_eq!(rig.esplora.state.lock().unwrap().broadcast_txs.len(), 0);

    // Untrusted group chat cannot be used as `--owner-chat`.
    let (same_chat_ok, same_chat_err) = rig.pls_raw(
        "you",
        &[
            "--chat",
            "grp_practice",
            "--owner-chat",
            "grp_practice",
            "fund",
            "--escrow",
            &escrow_id,
        ],
    );
    assert!(!same_chat_ok);
    assert!(same_chat_err["error"]
        .as_str()
        .unwrap()
        .contains("unsafe_owner_chat"));

    // Spawn a thread simulating the human owner (`miguel`) pressing `approve` in `chat_owner_miguel`.
    let g_script = rig.ghostly_script.clone();
    let g_home = rig.ghostly_home.clone();
    let approver = thread::spawn(move || {
        for _ in 0..30 {
            thread::sleep(std::time::Duration::from_millis(100));
            let out = Command::new(&g_script)
                .args([
                    "--profile",
                    "miguel",
                    "--home",
                    g_home.to_str().unwrap(),
                    "chat",
                    "history",
                    "chat_owner_miguel",
                ])
                .output()
                .unwrap();
            let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
            if let Some(msgs) = v["messages"].as_array() {
                if let Some(last) = msgs
                    .iter()
                    .rev()
                    .find(|m| m["card"]["closed"] == json!(false))
                {
                    let mid = last["id"].as_str().unwrap();
                    let _ = Command::new(&g_script)
                        .args([
                            "--profile",
                            "miguel",
                            "--home",
                            g_home.to_str().unwrap(),
                            "button",
                            "press",
                            "chat_owner_miguel",
                            mid,
                            "approve",
                        ])
                        .output();
                    return;
                }
            }
        }
    });

    let funded = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "--owner-chat",
            "chat_owner_miguel",
            "--approval-timeout",
            "5",
            "fund",
            "--escrow",
            &escrow_id,
        ],
    );
    approver.join().unwrap();
    assert_eq!(funded["broadcast"], true);
    assert_eq!(funded["state"], "funded_mempool");
    assert_eq!(rig.esplora.state.lock().unwrap().broadcast_txs.len(), 1);

    // 4. Watcher sees 0-conf `funded_mempool`, then 1-conf `funded_confirmed` once a block mines.
    let w0 = rig.pls(
        "you",
        &["--chat", "grp_practice", "watch", "--escrow", &escrow_id],
    );
    assert_eq!(w0["state"], "funded_mempool");

    rig.esplora.mine_block();
    let funded_action_msg = funded["action_msg_id"].as_str().unwrap();
    rig.ghostly_call(
        "ana",
        &[
            "button",
            "press",
            "grp_practice",
            funded_action_msg,
            "release",
        ],
    );
    let w1 = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "watch",
            "--escrow",
            &escrow_id,
            "--until",
            "funded_confirmed",
            "--timeout",
            "5",
        ],
    );
    assert_eq!(w1["state"], "funded_confirmed");
    assert!(w1["button_presses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["button"] == "release"));

    // 5. Cooperative 2-of-2 release: Buyer signs 1/2, Seller attaches deliverable & co-signs 2/2 -> broadcasts!
    let r1 = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "release",
            "--escrow",
            &escrow_id,
            "--delivery",
            delivery.to_str().unwrap(),
            "--confirm",
        ],
    );
    assert_eq!(r1["published"], true);
    assert_eq!(r1["broadcast"], false);
    assert_eq!(r1["state"], "settling");

    let r2 = rig.pls(
        "ana",
        &[
            "--chat",
            "grp_practice",
            "release",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    assert_eq!(r2["broadcast"], true);
    assert_eq!(r2["state"], "settled");
    assert_eq!(r2["spend"]["outputs"][0]["address"], seller_wallet);
    assert!(r2["spend"]["outputs"][0]["sats"].as_u64().unwrap() > 49_000);
    assert_eq!(rig.esplora.state.lock().unwrap().broadcast_txs.len(), 2);
}

#[test]
fn dispute_and_arbitrator_split_ruling_end_to_end() {
    let rig = TestRig::new("dispute");
    let deal = rig.write_file(
        "deal.txt",
        b"Deliver responsive SVG illustrations for 60,000 sats.\n",
    );
    let evidence = rig.write_file("broken-svg.png", b"\x89PNG-mock-evidence-bytes");

    let buyer_wallet = rig.pls("you", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    let seller_wallet = rig.pls("ana", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    rig.esplora
        .fund_address(&buyer_wallet, &"bb".repeat(32), 0, 120_000, true);

    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "SVG Illustrations",
            "--amount",
            "60000",
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "signet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap().to_string();

    for (who, role) in [("ana", "seller"), ("leo", "arbitrator"), ("ana", "seller")] {
        rig.pls(
            who,
            &[
                "--chat",
                "grp_practice",
                "join",
                "--escrow",
                &escrow_id,
                "--role",
                role,
                "--document",
                deal.to_str().unwrap(),
            ],
        );
    }
    rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "fund",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    rig.esplora.mine_block();

    // Buyer opens a dispute with content-addressed evidence.
    let disp = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "dispute",
            "--escrow",
            &escrow_id,
            "--reason",
            "Missing viewBox on mobile icons",
            "--evidence",
            evidence.to_str().unwrap(),
        ],
    );
    assert_eq!(disp["state"], "disputed");
    assert_eq!(disp["evidence"].as_array().unwrap().len(), 1);

    // Non-arbitrator cannot initiate an arbitration award!
    let (unauth_ok, unauth_err) = rig.pls_raw(
        "ana",
        &[
            "--chat",
            "grp_practice",
            "arbitrate",
            "--escrow",
            &escrow_id,
            "--award",
            "seller",
            "--confirm",
        ],
    );
    assert!(!unauth_ok);
    assert!(unauth_err["error"]
        .as_str()
        .unwrap()
        .contains("unauthorized_role"));

    // Arbitrator proposes a 20k/40k split (`1/2`), Buyer co-signs (`2/2`) -> broadcasts!
    let pay_seller = format!("{seller_wallet}:20000");
    let arb1 = rig.pls(
        "leo",
        &[
            "--chat",
            "grp_practice",
            "arbitrate",
            "--escrow",
            &escrow_id,
            "--pay",
            &pay_seller,
            "--rest-to",
            &buyer_wallet,
            "--confirm",
        ],
    );
    assert_eq!(arb1["published"], true);
    assert_eq!(arb1["broadcast"], false);

    let arb2 = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "arbitrate",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    assert_eq!(arb2["broadcast"], true);
    assert_eq!(arb2["state"], "settled");
    assert_eq!(arb2["spend"]["outputs"][0]["sats"], 20_000);
    assert!(arb2["spend"]["outputs"][1]["sats"].as_u64().unwrap() > 39_000);
}

#[test]
fn security_gates_mainnet_tampered_address_and_zero_nostr_leak() {
    let rig = TestRig::new("sec");
    let deal = rig.write_file("deal.txt", b"Security negative test vector.\n");

    // 1. Mainnet is locked off (`mainnet_disabled`).
    for bad_net in ["bitcoin", "mainnet"] {
        let (ok, err) = rig.pls_raw(
            "you",
            &[
                "--chat",
                "grp_practice",
                "propose",
                "--title",
                "Forbidden Mainnet",
                "--amount",
                "50000",
                "--document",
                deal.to_str().unwrap(),
                "--network",
                bad_net,
            ],
        );
        assert!(!ok);
        assert!(err["error"].as_str().unwrap().contains("mainnet_disabled"));
    }

    // 2. Nostr-only subcommands refuse when `--via ghostly` is set.
    let (nostr_ok, nostr_err) = rig.pls_raw("you", &["market", "list"]);
    assert!(!nostr_ok);
    assert!(nostr_err["error"]
        .as_str()
        .unwrap()
        .contains("disabled when --via ghostly is set"));

    // 3. Tampering with `card.address` in chat history blocks funding (`address_mismatch`)!
    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "Tamper Check",
            "--amount",
            "40000",
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap().to_string();
    for (who, role) in [("ana", "seller"), ("leo", "arbitrator"), ("ana", "seller")] {
        rig.pls(
            who,
            &[
                "--chat",
                "grp_practice",
                "join",
                "--escrow",
                &escrow_id,
                "--role",
                role,
                "--document",
                deal.to_str().unwrap(),
            ],
        );
    }
    let joined = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "watch",
            "--escrow",
            &escrow_id,
            "--until",
            "joined",
        ],
    );
    let real_safe = joined["recomputed_address"].as_str().unwrap().to_string();

    // Attacker injects a fake card block in the group replacing `address` with Seller's single-sig wallet!
    let attacker_addr = rig.pls("ana", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(real_safe, attacker_addr);
    let mut forged_card = joined["card"].clone();
    forged_card["address"] = json!(attacker_addr);
    let forged_msg = format!(
        "Spoofed card\n```pls-escrow-card\n{}\n```",
        serde_json::to_string(&forged_card).unwrap()
    );
    rig.ghostly_call(
        "ana",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &forged_msg,
        ],
    );

    let (fund_ok, fund_err) = rig.pls_raw(
        "you",
        &[
            "--chat",
            "grp_practice",
            "fund",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    assert!(!fund_ok);
    assert!(
        fund_err["error"]
            .as_str()
            .unwrap()
            .contains("address_mismatch"),
        "expected address_mismatch, got: {fund_err}"
    );
}

#[test]
fn cooperative_refund_owner_rejection_and_ghostly_demo() {
    let rig = TestRig::new("refund");
    let deal = rig.write_file("deal.txt", b"Cooperative refund + owner reject test.\n");

    // Verify built-in `pls --via ghostly demo --offline` runs in <2s with loopback shim.
    let demo_out = Command::new(&rig.pls_bin)
        .args([
            "--json",
            "--home",
            rig.dir.join("demo-home").to_str().unwrap(),
            "--via",
            "ghostly",
            "demo",
            "--offline",
            "--network",
            "mutinynet",
        ])
        .output()
        .unwrap();
    assert!(demo_out.status.success());
    let dv: Value = serde_json::from_slice(&demo_out.stdout).unwrap();
    assert_eq!(dv["ok"], true);
    assert_eq!(dv["mode"], "ghostly_wisp208");
    assert_eq!(dv["ghostly"]["state"], "joined");

    // Seed Buyer wallet for refund flow.
    let buyer_wallet = rig.pls("you", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    rig.esplora
        .fund_address(&buyer_wallet, &"cc".repeat(32), 0, 90_000, true);

    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "Refundable Task",
            "--amount",
            "45000",
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap().to_string();
    for (who, role) in [("ana", "seller"), ("leo", "arbitrator"), ("ana", "seller")] {
        rig.pls(
            who,
            &[
                "--chat",
                "grp_practice",
                "join",
                "--escrow",
                &escrow_id,
                "--role",
                role,
                "--document",
                deal.to_str().unwrap(),
            ],
        );
    }

    // Owner presses Reject in `chat_owner_miguel` -> `fund` must abort with `owner_rejected`!
    let g_script = rig.ghostly_script.clone();
    let g_home = rig.ghostly_home.clone();
    let rejecter = thread::spawn(move || {
        for _ in 0..30 {
            thread::sleep(std::time::Duration::from_millis(100));
            let out = Command::new(&g_script)
                .args([
                    "--profile",
                    "miguel",
                    "--home",
                    g_home.to_str().unwrap(),
                    "chat",
                    "history",
                    "chat_owner_miguel",
                ])
                .output()
                .unwrap();
            let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
            if let Some(msgs) = v["messages"].as_array() {
                if let Some(last) = msgs
                    .iter()
                    .rev()
                    .find(|m| m["card"]["closed"] == json!(false))
                {
                    let mid = last["id"].as_str().unwrap();
                    let _ = Command::new(&g_script)
                        .args([
                            "--profile",
                            "miguel",
                            "--home",
                            g_home.to_str().unwrap(),
                            "button",
                            "press",
                            "chat_owner_miguel",
                            mid,
                            "reject",
                        ])
                        .output();
                    return;
                }
            }
        }
    });

    let (rej_ok, rej_err) = rig.pls_raw(
        "you",
        &[
            "--chat",
            "grp_practice",
            "--owner-chat",
            "chat_owner_miguel",
            "--approval-timeout",
            "5",
            "fund",
            "--escrow",
            &escrow_id,
        ],
    );
    rejecter.join().unwrap();
    assert!(!rej_ok);
    assert!(rej_err["error"]
        .as_str()
        .unwrap()
        .contains("owner_rejected"));
    assert_eq!(rig.esplora.state.lock().unwrap().broadcast_txs.len(), 0);

    // Fund with `--yes`, confirm, and complete 2-of-2 cooperative refund back to Buyer.
    rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "fund",
            "--escrow",
            &escrow_id,
            "--yes",
        ],
    );
    rig.esplora.mine_block();

    let ref1 = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "refund",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    assert_eq!(ref1["published"], true);
    assert_eq!(ref1["state"], "settling");

    let ref2 = rig.pls(
        "ana",
        &[
            "--chat",
            "grp_practice",
            "refund",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    assert_eq!(ref2["broadcast"], true);
    assert_eq!(ref2["state"], "settled");
    assert_eq!(ref2["spend"]["outputs"][0]["address"], buyer_wallet);
}
