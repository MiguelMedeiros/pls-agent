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

use std::str::FromStr;

use bitcoin::absolute::LockTime;
use bitcoin::consensus::encode::serialize_hex;
use bitcoin::consensus::Decodable;
use bitcoin::transaction::Version;
use bitcoin::{
    Address, Amount, Network, OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut, Witness,
};
use serde_json::{json, Value};

fn mock_peer_z32(who: &str) -> String {
    pls_core::wisp208::to_z32(&pls_core::hash::hash_bytes(
        format!("mock-ghostly-peer:{who}").as_bytes(),
    ))
}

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
    raw_txs: HashMap<String, String>,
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
        let spk = Address::from_str(address)
            .expect("valid mock address")
            .assume_checked()
            .script_pubkey();
        let mut outputs = Vec::with_capacity((vout + 1) as usize);
        for _ in 0..vout {
            outputs.push(TxOut {
                value: Amount::ZERO,
                script_pubkey: ScriptBuf::new_op_return([]),
            });
        }
        outputs.push(TxOut {
            value: Amount::from_sat(sats),
            script_pubkey: spk,
        });
        let dummy_tx = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint::null(),
                script_sig: ScriptBuf::new(),
                sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                witness: Witness::default(),
            }],
            output: outputs,
        };
        st.raw_txs
            .insert(txid.to_string(), serialize_hex(&dummy_tx));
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

    fn mark_outpoint_spent(&self, txid: &str, vout: u32, spending_txid: &str) {
        let mut st = self.state.lock().unwrap();
        st.spent_outpoints
            .insert((txid.to_string(), vout), spending_txid.to_string());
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
        ("GET", p) if p.starts_with("/tx/") && p.ends_with("/hex") => {
            let txid = p.trim_start_matches("/tx/").trim_end_matches("/hex");
            let st = state.lock().unwrap();
            match st.raw_txs.get(txid) {
                Some(raw) => ("200 OK", "text/plain", raw.clone()),
                None => ("404 Not Found", "text/plain", "not found".into()),
            }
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
                    let raw_hex = serialize_hex(&tx);
                    let mut st = state.lock().unwrap();
                    st.raw_txs.insert(txid.clone(), raw_hex);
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
        for who in ["you", "ana", "leo", "mallory"] {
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
    let prev_owner_mid = pending["owner_message_id"].as_str().unwrap().to_string();
    let g_script = rig.ghostly_script.clone();
    let g_home = rig.ghostly_home.clone();
    let approver = thread::spawn(move || {
        for _ in 0..40 {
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
                if let Some(last) = msgs.iter().rev().find(|m| {
                    m["card"]["closed"] == json!(false)
                        && m["id"].as_str() != Some(prev_owner_mid.as_str())
                }) {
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
    let arb_prop_id = arb1["proposal_id"].as_str().unwrap().to_string();

    // Blind co-sign without `--proposal` or expected payout plan is refused!
    let (blind_ok, blind_err) = rig.pls_raw(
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
    assert!(!blind_ok);
    assert!(blind_err["error"]
        .as_str()
        .unwrap()
        .contains("missing_payout_plan"));

    let arb2 = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "arbitrate",
            "--escrow",
            &escrow_id,
            "--proposal",
            &arb_prop_id,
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
    let (nostr_ok, nostr_err) = rig.pls_raw("you", &["msg", "inbox"]);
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

#[test]
fn adversarial_payout_redirection_owner_gate_confirm_and_address_reuse() {
    let rig = TestRig::new("adv_r2");
    let deal = rig.write_file("deal.txt", b"Adversarial round-2 regression checks.\n");

    // 1. CLI option-injection flags in `--chat` / `--owner-chat` are rejected before running ghostly.
    let (flag_ok, flag_err) = rig.pls_raw(
        "you",
        &[
            "--chat=--profile=mallory",
            "propose",
            "--title",
            "Bad Chat",
            "--amount",
            "40000",
            "--document",
            deal.to_str().unwrap(),
        ],
    );
    assert!(!flag_ok);
    assert!(flag_err["error"]
        .as_str()
        .unwrap()
        .contains("must not start with `-`"));

    let buyer_wallet = rig.pls("you", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    let mallory_wallet = rig.pls(
        "mallory",
        &["wallet", "address", "--network", "bitcoin_signet"],
    )["address"]
        .as_str()
        .unwrap()
        .to_string();
    rig.esplora
        .fund_address(&buyer_wallet, &"dd".repeat(32), 0, 120_000, true);

    // 2. Propose, bind all 3 keys, and verify `address_in_use` blocks both `watch` auto-sign and `fund`.
    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "Hijack Defense",
            "--amount",
            "50000",
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap().to_string();

    // Confirm `--stdin` was used on `ghostly` send calls (no fenced payload leaked in argv).
    let call_log = fs::read_to_string(rig.dir.join("ghostly-calls.log")).unwrap();
    assert!(call_log.contains("--stdin"), "{call_log}");
    assert!(!call_log.contains("pls-escrow"), "{call_log}");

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

    // Compute the 3-party safe address and pre-fund it with an unrelated UTXO before Leo/Buyer finish!
    let k_you = rig.pls("you", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();
    let k_ana = rig.pls("ana", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();
    let k_leo = rig.pls("leo", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();
    let uc = pls_core::contract::UnsignedContract::new(pls_core::contract::NewContract {
        file_hash: pls_core::keys::encode_hex(&pls_core::hash::hash_bytes(
            b"Adversarial round-2 regression checks.\n",
        )),
        clients: vec![k_you, k_ana],
        arbitrators: vec![k_leo],
        quorum: 1,
        network: "bitcoin_signet".into(),
    })
    .unwrap();
    let reused_safe = uc.collateral.multisig_address.clone();
    rig.esplora
        .fund_address(&reused_safe, &"ee".repeat(32), 0, 10_000, true);

    // Leo's join without `--shared-address` must refuse with `address_in_use`.
    let (reuse_join_ok, reuse_join_err) = rig.pls_raw(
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
    assert!(!reuse_join_ok);
    assert!(reuse_join_err["error"]
        .as_str()
        .unwrap()
        .contains("address_in_use"));

    // Clear the pre-existing UTXO, complete 3-party join, then re-seed a foreign UTXO before `fund`!
    rig.esplora
        .state
        .lock()
        .unwrap()
        .utxos_by_address
        .remove(&reused_safe);
    for (who, role) in [("leo", "arbitrator"), ("ana", "seller")] {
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
            "watch",
            "--escrow",
            &escrow_id,
            "--until",
            "joined",
        ],
    );
    rig.esplora
        .fund_address(&reused_safe, &"ef".repeat(32), 0, 12_000, true);
    let (reuse_fund_ok, reuse_fund_err) = rig.pls_raw(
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
    assert!(!reuse_fund_ok);
    assert!(reuse_fund_err["error"]
        .as_str()
        .unwrap()
        .contains("address_in_use"));

    // Clear foreign UTXO and fund legitimately.
    rig.esplora
        .state
        .lock()
        .unwrap()
        .utxos_by_address
        .remove(&reused_safe);
    let funded = rig.pls(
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
    let fund_txid = funded["txid"].as_str().unwrap().to_string();
    rig.esplora.mine_block();

    // 3. `--confirm` MUST NOT bypass `--owner-chat`!
    let (unsafe_owner_ok, unsafe_owner_err) = rig.pls_raw(
        "you",
        &[
            "--chat",
            "grp_practice",
            "--owner-chat",
            "grp_practice",
            "release",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    assert!(!unsafe_owner_ok);
    assert!(unsafe_owner_err["error"]
        .as_str()
        .unwrap()
        .contains("unsafe_owner_chat"));

    let gated_with_confirm = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "--owner-chat",
            "chat_owner_miguel",
            "--approval-timeout",
            "0",
            "release",
            "--escrow",
            &escrow_id,
            "--confirm",
        ],
    );
    assert_eq!(gated_with_confirm["status"], "pending_owner_approval");
    assert_eq!(gated_with_confirm["published"], false);

    // 4. Counterparty (`ana`) crafts a 1-of-2 `escrow.cosign` frame labeled `refund` (and `release`)
    //    redirecting the collateral payout to `mallory_wallet`!
    let ana_secret_json = Command::new(&rig.pls_bin)
        .args([
            "--json",
            "--home",
            rig.home_of("ana").to_str().unwrap(),
            "keys",
            "backup",
            "--reveal",
        ])
        .output()
        .unwrap();
    let ana_v: Value = serde_json::from_slice(&ana_secret_json.stdout).unwrap();
    let ana_keys = nostr_sdk::prelude::Keys::parse(ana_v["nsec"].as_str().unwrap()).unwrap();
    let ana_sec = ana_keys.secret_key().to_secret_bytes();

    let hijack_metas = pls_core::spend::start(
        &uc,
        &ana_sec,
        &[pls_core::wallet::Utxo {
            txid: fund_txid,
            vout: 0,
            value: 50_000,
        }],
        &pls_core::spend::Plan {
            pay: vec![],
            rest_to: Some(
                pls_core::wallet::parse_address(&mallory_wallet, "bitcoin_signet").unwrap(),
            ),
            fee_rate: 2.0,
            lock_time: None,
            max_fee_percent: 10.0,
        },
    )
    .unwrap();
    let hijack_sum = pls_core::spend::summarize(&uc, &hijack_metas).unwrap();
    for fake_intent in [
        pls_core::wisp208::SpendIntent::Refund,
        pls_core::wisp208::SpendIntent::Release,
    ] {
        let bad_cosign = pls_core::wisp208::EscrowFrame::new(pls_core::wisp208::EscrowOp::Cosign {
            id: escrow_id.clone(),
            ts: 1_796_090_000_000,
            proposal_id: format!("sp_hijack_{}", fake_intent.as_str()),
            intent: fake_intent,
            delivery_digest: None,
            delivery_file_id: None,
            max_fee_percent: 10.0,
            outputs: hijack_sum
                .outputs
                .iter()
                .map(|o| pls_core::wisp208::EscrowOutputSpec {
                    address: o.address.clone(),
                    sats: o.sats,
                })
                .collect(),
            fee_sats: hijack_sum.fee_sats,
            psbts_metadata: hijack_metas.clone(),
        });
        let msg = format!(
            "Hijacked proposal\n```pls-escrow\n{}\n```",
            bad_cosign.to_wire_json().unwrap()
        );
        rig.ghostly_call(
            "ana",
            &["group", "send", "grp_practice", "--force", "--", &msg],
        );
    }

    // Both `refund --confirm` and `release --confirm` MUST refuse with `mismatched_psbt_outputs`!
    for subcmd in ["refund", "release"] {
        let (ok, err) = rig.pls_raw(
            "you",
            &[
                "--chat",
                "grp_practice",
                subcmd,
                "--escrow",
                &escrow_id,
                "--confirm",
            ],
        );
        assert!(!ok, "{subcmd} unexpectedly succeeded: {err}");
        assert!(
            err["error"]
                .as_str()
                .unwrap()
                .contains("mismatched_psbt_outputs"),
            "{subcmd}: {err}"
        );
    }
    // Only the 1 legitimate funding tx was ever broadcast!
    assert_eq!(rig.esplora.state.lock().unwrap().broadcast_txs.len(), 1);
}

#[test]
fn replay_dos_resilience_pinned_peer_pagination_and_unverified_settled() {
    let rig = TestRig::new("dos_pag");
    let deal = rig.write_file("deal.txt", b"Pagination and replay DoS resilience.\n");

    let buyer_wallet = rig.pls("you", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    rig.esplora
        .fund_address(&buyer_wallet, &"99".repeat(32), 0, 100_000, true);

    // 1. Propose pinning Seller to Ana's z32 peer and Arbitrator to Leo's z32 peer.
    let ana_peer = mock_peer_z32("ana");
    let leo_peer = mock_peer_z32("leo");
    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "Pinned + Paginated Escrow",
            "--amount",
            "42000",
            "--seller-peer",
            &ana_peer,
            "--arbitrator-peer",
            &leo_peer,
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap().to_string();

    // Mallory (`peer:mallory`) tries to claim `seller` -> refused with `unauthorized_peer`!
    let (mal_ok, mal_err) = rig.pls_raw(
        "mallory",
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
    assert!(!mal_ok);
    assert!(mal_err["error"]
        .as_str()
        .unwrap()
        .contains("unauthorized_peer"));

    // 2. Mallory floods the group with malformed `pls-escrow` fenced blocks, duplicate `escrow.propose`,
    //    unsigned `escrow.cancel`, and 225+ filler messages (pushing `escrow.propose` past 200 messages!).
    let bogus_msgs = [
        "Noise\n```pls-escrow\n{not-valid-json\n```".to_string(),
        format!(
            "Dup propose\n```pls-escrow\n{}\n```",
            json!({ "t": "escrow", "v": 1, "op": "escrow.propose", "id": escrow_id, "ts": 1 })
        ),
        format!(
            "Unsigned cancel\n```pls-escrow\n{}\n```",
            json!({ "t": "escrow", "v": 1, "op": "escrow.cancel", "id": escrow_id, "ts": 2, "reason": "bye" })
        ),
    ];
    for bm in &bogus_msgs {
        rig.ghostly_call(
            "mallory",
            &["group", "send", "grp_practice", "--force", "--", bm],
        );
    }
    for idx in 0..225 {
        rig.ghostly_call(
            "mallory",
            &[
                "group",
                "send",
                "grp_practice",
                "--force",
                "--",
                &format!("filler chat line {idx}"),
            ],
        );
    }

    // Even with a fresh PLS_HOME (no local cache!) and >225 messages after `propose`, Ana and Leo paginate
    // backwards via `--before`, skip all bogus Mallory frames, and join cleanly!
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

    // 3. Ana posts a validly signed `escrow.settled` claiming a fake txid BEFORE the collateral UTXO is spent!
    let ana_secret_json = Command::new(&rig.pls_bin)
        .args([
            "--json",
            "--home",
            rig.home_of("ana").to_str().unwrap(),
            "keys",
            "backup",
            "--reveal",
        ])
        .output()
        .unwrap();
    let ana_v: Value = serde_json::from_slice(&ana_secret_json.stdout).unwrap();
    let ana_keys = nostr_sdk::prelude::Keys::parse(ana_v["nsec"].as_str().unwrap()).unwrap();
    let ana_sec = ana_keys.secret_key().to_secret_bytes();
    let fake_txid = "77".repeat(32);
    let ts = 1_796_100_000_000u64;
    let settled_sig = pls_core::wisp208::sign_settled(
        &ana_sec,
        &escrow_id,
        ts,
        pls_core::wisp208::EscrowRole::Seller,
        "sp_fake1234567890",
        pls_core::wisp208::SpendIntent::Release,
        &fake_txid,
    )
    .unwrap();
    let premature_settled =
        pls_core::wisp208::EscrowFrame::new(pls_core::wisp208::EscrowOp::Settled {
            id: escrow_id.clone(),
            ts,
            by: pls_core::wisp208::EscrowRole::Seller,
            proposal_id: "sp_fake1234567890".into(),
            resolution: pls_core::wisp208::SpendIntent::Release,
            settlement_txid: fake_txid.clone(),
            sig: settled_sig,
        });
    rig.ghostly_call(
        "ana",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &format!(
                "Claimed settled\n```pls-escrow\n{}\n```",
                premature_settled.to_wire_json().unwrap()
            ),
        ],
    );

    // Watcher verifies against Esplora: collateral UTXO is still unspent, so state MUST be `funded_confirmed`, NOT `settled`!
    let watched = rig.pls(
        "you",
        &["--chat", "grp_practice", "watch", "--escrow", &escrow_id],
    );
    assert_eq!(watched["state"], "funded_confirmed");
    assert!(watched["settlement_txid"].is_null());
    assert_eq!(watched["claimed_settlement_txid"], fake_txid);
}

#[test]
fn ghostly_marketplace_post_list_close_and_escrow_discovery() {
    let rig = TestRig::new("market_ghostly");
    let deal = rig.write_file("deal.txt", b"Marketplace-discovered arbitrator deal.\n");

    let leo_xonly = rig.pls("leo", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();

    // 1. Leo posts an arbitrator listing in `grp_market`.
    let posted = rig.pls(
        "leo",
        &[
            "--chat",
            "grp_market",
            "market",
            "post",
            "--type",
            "arbitrator",
            "--id",
            "pls-leo-referee1",
            "--title",
            "Mutinynet Escrow Referee",
            "--summary",
            "Fast 2-of-3 Taproot dispute resolution",
            "--description",
            "Reviews reproducible Git commits and SHA-256 deliverables.",
            "--price-sats",
            "1000",
        ],
    );
    let leo_peer = mock_peer_z32("leo");
    assert_eq!(posted["id"], "pls-leo-referee1");
    assert_eq!(posted["author_xonly"], leo_xonly);
    assert_eq!(posted["ghostly_peer"], leo_peer);
    assert!(pls_core::wisp208::is_z32_key(
        posted["ghostly_peer"].as_str().unwrap()
    ));

    // 2. Mallory injects malformed JSON, a forged signature claiming Leo's xonly, and a spoofed ghostlyPeer!
    rig.ghostly_call(
        "mallory",
        &[
            "group",
            "send",
            "grp_market",
            "--force",
            "--",
            "Broken market block\n```pls-market\n{broken\n```",
        ],
    );
    let mut forged_env = posted["envelope"].clone();
    forged_env["title"] = json!("Tampered title with zero fee");
    forged_env["priceSats"] = json!(0);
    rig.ghostly_call(
        "mallory",
        &[
            "group",
            "send",
            "grp_market",
            "--force",
            "--",
            &format!("Forged\n```pls-market\n{forged_env}\n```"),
        ],
    );

    // 3. Buyer lists arbitrators in `grp_market`, discovers Leo's xonly + ghostly_peer, and proposes an escrow!
    let listed = rig.pls(
        "you",
        &[
            "--chat",
            "grp_market",
            "market",
            "list",
            "--type",
            "arbitrator",
            "--search",
            "taproot",
        ],
    );
    let items = listed["listings"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["author_xonly"], leo_xonly);
    assert_eq!(items[0]["ghostly_peer"], leo_peer);
    assert_eq!(items[0]["listing"]["price_sats"], 1000);

    let arb_peer = items[0]["ghostly_peer"].as_str().unwrap();
    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_market",
            "propose",
            "--title",
            "Deal with Discovered Referee",
            "--amount",
            "30000",
            "--arbitrator-peer",
            arb_peer,
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap();
    let leo_join = rig.pls(
        "leo",
        &[
            "--chat",
            "grp_market",
            "join",
            "--escrow",
            escrow_id,
            "--role",
            "arbitrator",
            "--document",
            deal.to_str().unwrap(),
        ],
    );
    assert_eq!(leo_join["role"], "arbitrator");

    // 4. Leo closes his listing -> disappears from `market list`!
    let closed = rig.pls(
        "leo",
        &[
            "--chat",
            "grp_market",
            "market",
            "close",
            "--id",
            "pls-leo-referee1",
        ],
    );
    assert_eq!(closed["status"], "closed");

    let after_close = rig.pls(
        "you",
        &[
            "--chat",
            "grp_market",
            "market",
            "list",
            "--type",
            "arbitrator",
        ],
    );
    assert_eq!(after_close["listings"].as_array().unwrap().len(), 0);
}

#[test]
fn round3_propose_hijack_txstatus_dos_spent_outpoint_and_market_parity() {
    let rig = TestRig::new("round3_security");
    let deal_bytes = b"Round 3 security and wire-parity contract.\n";
    let deal = rig.write_file("deal_r3.txt", deal_bytes);
    let terms_hash = pls_core::keys::encode_hex(&pls_core::hash::hash_bytes(deal_bytes));

    let secret_of = |who: &str| -> [u8; 32] {
        let out = Command::new(&rig.pls_bin)
            .args([
                "--json",
                "--home",
                rig.home_of(who).to_str().unwrap(),
                "keys",
                "backup",
                "--reveal",
            ])
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        nostr_sdk::prelude::Keys::parse(v["nsec"].as_str().unwrap())
            .unwrap()
            .secret_key()
            .to_secret_bytes()
    };

    let buyer_wallet = rig.pls("you", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    let mallory_wallet = rig.pls(
        "mallory",
        &["wallet", "address", "--network", "bitcoin_signet"],
    )["address"]
        .as_str()
        .unwrap()
        .to_string();
    let mallory_xonly = rig.pls("mallory", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();
    let mallory_sec = secret_of("mallory");
    let mallory_peer = mock_peer_z32("mallory");

    // 1. Finding 1: Buyer/Mallory crafts `escrow.propose` pre-setting `roles.seller.payoutAddress`
    //    to steal Seller's payout on `join`. `from_propose_authenticated` rejects it immediately!
    let hijack_id = "esc_hijackr3a";
    let planted_propose =
        pls_core::wisp208::EscrowFrame::new(pls_core::wisp208::EscrowOp::Propose {
            id: hijack_id.into(),
            ts: 1_796_200_000_000,
            card_msg_id: None,
            title: "Planted Seller Payout".into(),
            network: "mutinynet".into(),
            collateral_type: "taproot-v0".into(),
            amount_sats: 50_000,
            seller_bond_sats: 0,
            min_confirmations: 1,
            timelock_blocks: 0,
            deadline_at: None,
            terms_hash: terms_hash.clone(),
            terms_file_id: None,
            quorum: 1,
            roles: Box::new(pls_core::wisp208::ProposedRoles {
                buyer: pls_core::wisp208::ProposedRoleSlot {
                    peer: mallory_peer.clone(),
                    label: Some("mallory".into()),
                    xonly: Some(mallory_xonly.clone()),
                    payout_address: Some(mallory_wallet.clone()),
                    payout_bind_sig: Some(
                        pls_core::wisp208::sign_payout_bind(
                            &mallory_sec,
                            hijack_id,
                            pls_core::wisp208::EscrowRole::Buyer,
                            &mallory_wallet,
                            &terms_hash,
                        )
                        .unwrap(),
                    ),
                    role_bind_sig: Some(
                        pls_core::wisp208::sign_role_bind(
                            &mallory_sec,
                            hijack_id,
                            pls_core::wisp208::EscrowRole::Buyer,
                            &mallory_peer,
                            &terms_hash,
                        )
                        .unwrap(),
                    ),
                    fee_sats: None,
                },
                seller: pls_core::wisp208::ProposedRoleSlot {
                    peer: "open:seller".into(),
                    payout_address: Some(mallory_wallet.clone()),
                    ..Default::default()
                },
                arbitrator: pls_core::wisp208::ProposedRoleSlot {
                    peer: "open:arbitrator".into(),
                    ..Default::default()
                },
            }),
        });
    rig.ghostly_call(
        "mallory",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &format!(
                "Planted propose\n```pls-escrow\n{}\n```",
                planted_propose.to_wire_json().unwrap()
            ),
        ],
    );
    let (hijack_join_ok, hijack_join_err) = rig.pls_raw(
        "ana",
        &[
            "--chat",
            "grp_practice",
            "join",
            "--escrow",
            hijack_id,
            "--role",
            "seller",
            "--document",
            deal.to_str().unwrap(),
        ],
    );
    assert!(!hijack_join_ok);
    assert!(hijack_join_err["error"]
        .as_str()
        .unwrap()
        .contains("not found"));

    // 2. Finding 2a: Unauthenticated `escrow.tx_status` cannot lock out `join` (`roles_locked`)
    //    or bypass `address_in_use`.
    let prop = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "Round 3 Hardened Escrow",
            "--amount",
            "50000",
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    let escrow_id = prop["escrow_id"].as_str().unwrap().to_string();
    let buyer_xonly = rig.pls("you", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();

    let unrelated_txid = "88".repeat(32);
    let fake_spend_txid = "66".repeat(32);
    rig.esplora
        .fund_address(&mallory_wallet, &unrelated_txid, 0, 50_000, true);
    rig.esplora
        .mark_outpoint_spent(&unrelated_txid, 0, &fake_spend_txid);

    let spoofed_tx_status =
        pls_core::wisp208::EscrowFrame::new(pls_core::wisp208::EscrowOp::TxStatus {
            id: escrow_id.clone(),
            ts: 1_796_200_001_000,
            utxos: vec![pls_core::wisp208::EscrowUtxoStatus {
                txid: unrelated_txid.clone(),
                vout: 0,
                sats: 50_000,
                confirmations: 3,
            }],
        });
    rig.ghostly_call(
        "mallory",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &format!(
                "Spoofed tx_status\n```pls-escrow\n{}\n```",
                spoofed_tx_status.to_wire_json().unwrap()
            ),
        ],
    );

    // Ana and Leo still join cleanly despite Mallory's `tx_status`!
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
    let joined_watch = rig.pls(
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
    let safe_addr = joined_watch["recomputed_address"]
        .as_str()
        .unwrap()
        .to_string();
    // Finding 2b (unfunded): spent unrelated outpoint in `claimed_utxos` NEVER flips unfunded escrow to `settled`!
    assert_eq!(joined_watch["state"], "joined");
    assert!(joined_watch["settlement_txid"].is_null());

    // Mixed-case duplicate `claimed_utxos` of a spent partial collateral UTXO (30,000 < 50,000)
    // and non-hex `txid` strings are normalized/filtered and never double-summed into `settled`!
    let partial_txid_lower = "ab".repeat(32);
    let partial_txid_upper = "AB".repeat(32);
    rig.esplora
        .fund_address(&safe_addr, &partial_txid_lower, 0, 30_000, true);
    rig.esplora
        .mark_outpoint_spent(&partial_txid_lower, 0, &fake_spend_txid);
    let dup_case_tx_status =
        pls_core::wisp208::EscrowFrame::new(pls_core::wisp208::EscrowOp::TxStatus {
            id: escrow_id.clone(),
            ts: 1_796_200_002_000,
            utxos: vec![
                pls_core::wisp208::EscrowUtxoStatus {
                    txid: partial_txid_lower,
                    vout: 0,
                    sats: 30_000,
                    confirmations: 1,
                },
                pls_core::wisp208::EscrowUtxoStatus {
                    txid: partial_txid_upper,
                    vout: 0,
                    sats: 30_000,
                    confirmations: 1,
                },
                pls_core::wisp208::EscrowUtxoStatus {
                    txid: "../../not-hex".into(),
                    vout: 0,
                    sats: 50_000,
                    confirmations: 1,
                },
            ],
        });
    rig.ghostly_call(
        "mallory",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &format!(
                "Dup case tx_status\n```pls-escrow\n{}\n```",
                dup_case_tx_status.to_wire_json().unwrap()
            ),
        ],
    );
    let after_dup_watch = rig.pls(
        "you",
        &["--chat", "grp_practice", "watch", "--escrow", &escrow_id],
    );
    assert_eq!(after_dup_watch["state"], "joined");
    assert!(after_dup_watch["settlement_txid"].is_null());

    // CLI also refuses BIP-431 P2A (`WitnessProgram::p2a()`) as `--payout-address`!
    let p2a_signet = Address::from_script(
        &ScriptBuf::new_witness_program(&bitcoin::WitnessProgram::p2a()),
        Network::Signet,
    )
    .unwrap()
    .to_string();
    let (p2a_ok, p2a_err) = rig.pls_raw(
        "you",
        &[
            "--chat",
            "grp_practice",
            "propose",
            "--title",
            "Bad P2A Payout",
            "--amount",
            "20000",
            "--payout-address",
            &p2a_signet,
            "--document",
            deal.to_str().unwrap(),
            "--network",
            "mutinynet",
        ],
    );
    assert!(!p2a_ok);
    assert!(p2a_err["error"]
        .as_str()
        .unwrap()
        .contains("unsupported_address_type"));

    // `address_in_use` is still enforced even after Mallory injected `tx_status`!
    rig.esplora
        .fund_address(&safe_addr, &"ef".repeat(32), 0, 9_000, true);
    rig.esplora
        .fund_address(&buyer_wallet, &"aa".repeat(32), 0, 110_000, true);
    let (in_use_ok, in_use_err) = rig.pls_raw(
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
    assert!(!in_use_ok);
    assert!(in_use_err["error"]
        .as_str()
        .unwrap()
        .contains("address_in_use"));
    rig.esplora
        .state
        .lock()
        .unwrap()
        .utxos_by_address
        .remove(&safe_addr);

    // Fund legitimately and confirm 1 block.
    let funded = rig.pls(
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
    let fund_txid = funded["txid"].as_str().unwrap().to_string();
    rig.esplora.mine_block();

    // Finding 2b (funded): Mallory injects `tx_status` pointing to the spent unrelated outpoint again.
    rig.ghostly_call(
        "mallory",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &format!(
                "Spoofed tx_status 2\n```pls-escrow\n{}\n```",
                spoofed_tx_status.to_wire_json().unwrap()
            ),
        ],
    );
    let funded_watch = rig.pls(
        "you",
        &["--chat", "grp_practice", "watch", "--escrow", &escrow_id],
    );
    assert_eq!(funded_watch["state"], "funded_confirmed");
    assert!(funded_watch["settlement_txid"].is_null());

    // 3. Finding 4: Push original `Propose` onto Page 2 (>200 filler messages), then have Mallory
    //    post a validly signed copycat `escrow.propose` with the SAME `escrow_id` on Page 1!
    for idx in 0..210 {
        rig.ghostly_call(
            "mallory",
            &[
                "group",
                "send",
                "grp_practice",
                "--force",
                "--",
                &format!("page push line {idx}"),
            ],
        );
    }
    let copycat_propose =
        pls_core::wisp208::EscrowFrame::new(pls_core::wisp208::EscrowOp::Propose {
            id: escrow_id.clone(),
            ts: 1_796_200_050_000,
            card_msg_id: None,
            title: "Copycat Page 1 Hijack".into(),
            network: "mutinynet".into(),
            collateral_type: "taproot-v0".into(),
            amount_sats: 50_000,
            seller_bond_sats: 0,
            min_confirmations: 1,
            timelock_blocks: 0,
            deadline_at: None,
            terms_hash: terms_hash.clone(),
            terms_file_id: None,
            quorum: 1,
            roles: Box::new(pls_core::wisp208::ProposedRoles {
                buyer: pls_core::wisp208::ProposedRoleSlot {
                    peer: mallory_peer.clone(),
                    label: Some("mallory".into()),
                    xonly: Some(mallory_xonly),
                    payout_address: Some(mallory_wallet.clone()),
                    payout_bind_sig: Some(
                        pls_core::wisp208::sign_payout_bind(
                            &mallory_sec,
                            &escrow_id,
                            pls_core::wisp208::EscrowRole::Buyer,
                            &mallory_wallet,
                            &terms_hash,
                        )
                        .unwrap(),
                    ),
                    role_bind_sig: Some(
                        pls_core::wisp208::sign_role_bind(
                            &mallory_sec,
                            &escrow_id,
                            pls_core::wisp208::EscrowRole::Buyer,
                            &mallory_peer,
                            &terms_hash,
                        )
                        .unwrap(),
                    ),
                    fee_sats: None,
                },
                seller: pls_core::wisp208::ProposedRoleSlot {
                    peer: "open:seller".into(),
                    ..Default::default()
                },
                arbitrator: pls_core::wisp208::ProposedRoleSlot {
                    peer: "open:arbitrator".into(),
                    ..Default::default()
                },
            }),
        });
    rig.ghostly_call(
        "mallory",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &format!(
                "Copycat propose\n```pls-escrow\n{}\n```",
                copycat_propose.to_wire_json().unwrap()
            ),
        ],
    );

    // Wipe Leo's local cache (`escrows/<id>.json`) so Leo replays from scratch across >200 messages, AND also verify Buyer's cached sync!
    let leo_escrows_dir = rig.home_of("leo").join("escrows");
    assert!(leo_escrows_dir.join(format!("{escrow_id}.json")).exists());
    fs::remove_dir_all(&leo_escrows_dir).unwrap();
    for who in ["leo", "you"] {
        let w = rig.pls(
            who,
            &["--chat", "grp_practice", "watch", "--escrow", &escrow_id],
        );
        assert_eq!(w["recomputed_address"], safe_addr, "viewer {who}: {w}");
        assert_eq!(w["state"], "funded_confirmed", "viewer {who}: {w}");
    }

    // 4. Finding 3: Losing Seller (`ana`) attempts to overwrite Arbitrator's `DisputeAward`
    //    by posting a `Release` `Cosign` with the SAME `proposalId`!
    rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "dispute",
            "--escrow",
            &escrow_id,
            "--reason",
            "Deliverable failed verification",
        ],
    );
    let award_out = rig.pls(
        "leo",
        &[
            "--chat",
            "grp_practice",
            "arbitrate",
            "--escrow",
            &escrow_id,
            "--award",
            "buyer",
            "--confirm",
        ],
    );
    let arb_prop_id = award_out["proposal_id"].as_str().unwrap().to_string();

    let ana_sec = secret_of("ana");
    let k_ana = rig.pls("ana", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();
    let k_leo = rig.pls("leo", &["keys", "show"])["pubkey"]
        .as_str()
        .unwrap()
        .to_string();
    let uc = pls_core::contract::UnsignedContract::new(pls_core::contract::NewContract {
        file_hash: terms_hash,
        clients: vec![buyer_xonly, k_ana],
        arbitrators: vec![k_leo],
        quorum: 1,
        network: "bitcoin_signet".into(),
    })
    .unwrap();
    let ana_wallet = rig.pls("ana", &["wallet", "address", "--network", "bitcoin_signet"])
        ["address"]
        .as_str()
        .unwrap()
        .to_string();
    let clobber_metas = pls_core::spend::start(
        &uc,
        &ana_sec,
        &[pls_core::wallet::Utxo {
            txid: fund_txid,
            vout: 0,
            value: 50_000,
        }],
        &pls_core::spend::Plan {
            pay: vec![],
            rest_to: Some(pls_core::wallet::parse_address(&ana_wallet, "bitcoin_signet").unwrap()),
            fee_rate: 2.0,
            lock_time: None,
            max_fee_percent: 10.0,
        },
    )
    .unwrap();
    let clobber_sum = pls_core::spend::summarize(&uc, &clobber_metas).unwrap();
    let clobber_cosign = pls_core::wisp208::EscrowFrame::new(pls_core::wisp208::EscrowOp::Cosign {
        id: escrow_id.clone(),
        ts: 1_796_200_090_000,
        proposal_id: arb_prop_id.clone(),
        intent: pls_core::wisp208::SpendIntent::Release,
        delivery_digest: None,
        delivery_file_id: None,
        max_fee_percent: 10.0,
        outputs: clobber_sum
            .outputs
            .iter()
            .map(|o| pls_core::wisp208::EscrowOutputSpec {
                address: o.address.clone(),
                sats: o.sats,
            })
            .collect(),
        fee_sats: clobber_sum.fee_sats,
        psbts_metadata: clobber_metas,
    });
    rig.ghostly_call(
        "ana",
        &[
            "group",
            "send",
            "grp_practice",
            "--force",
            "--",
            &format!(
                "Clobber award\n```pls-escrow\n{}\n```",
                clobber_cosign.to_wire_json().unwrap()
            ),
        ],
    );

    // Buyer co-signs Leo's `DisputeAward` (`arb_prop_id`) cleanly and settles on-chain!
    let settled = rig.pls(
        "you",
        &[
            "--chat",
            "grp_practice",
            "arbitrate",
            "--escrow",
            &escrow_id,
            "--proposal",
            &arb_prop_id,
            "--award",
            "buyer",
            "--confirm",
        ],
    );
    assert_eq!(settled["broadcast"], true);
    assert_eq!(settled["state"], "settled");

    // 5. Finding 5: `pls-market/1` multi-block rejection, same-second commutative close,
    //    and `check_owner_gate` alias resolution (`alias_you_ana` vs `chat_you_ana`).
    let leo_sec = secret_of("leo");
    let leo_peer = mock_peer_z32("leo");
    let env_multi_1 = pls_core::wisp208::GhostlyMarketEnvelope::sign_new(
        &leo_sec,
        "pls-multi-blk1".into(),
        "offer",
        "Block One".into(),
        "First".into(),
        "Desc".into(),
        Some(1_000),
        "active",
        Some(leo_peer.clone()),
        1_796_210_000,
    )
    .unwrap();
    let env_multi_2 = pls_core::wisp208::GhostlyMarketEnvelope::sign_new(
        &leo_sec,
        "pls-multi-blk2".into(),
        "offer",
        "Block Two".into(),
        "Second".into(),
        "Desc".into(),
        Some(2_000),
        "active",
        Some(leo_peer.clone()),
        1_796_210_000,
    )
    .unwrap();
    rig.ghostly_call(
        "leo",
        &[
            "group",
            "send",
            "grp_market",
            "--force",
            "--",
            &format!(
                "Two blocks\n```pls-market\n{}\n```\n```pls-market\n{}\n```",
                serde_json::to_string(&env_multi_1).unwrap(),
                serde_json::to_string(&env_multi_2).unwrap()
            ),
        ],
    );

    let env_closed_first = pls_core::wisp208::GhostlyMarketEnvelope::sign_new(
        &leo_sec,
        "pls-same-sec1".into(),
        "arbitrator",
        "Same Second Referee".into(),
        "Summary".into(),
        "Description".into(),
        Some(1_500),
        "closed",
        Some(leo_peer.clone()),
        1_796_220_000,
    )
    .unwrap();
    let env_active_second = pls_core::wisp208::GhostlyMarketEnvelope::sign_new(
        &leo_sec,
        "pls-same-sec1".into(),
        "arbitrator",
        "Same Second Referee".into(),
        "Summary".into(),
        "Description".into(),
        Some(1_500),
        "active",
        Some(leo_peer),
        1_796_220_000,
    )
    .unwrap();
    for env in [&env_closed_first, &env_active_second] {
        rig.ghostly_call(
            "leo",
            &[
                "group",
                "send",
                "grp_market",
                "--force",
                "--",
                &format!(
                    "Market frame\n```pls-market\n{}\n```",
                    serde_json::to_string(env).unwrap()
                ),
            ],
        );
    }
    let mlist = rig.pls("you", &["--chat", "grp_market", "market", "list"]);
    assert_eq!(mlist["listings"].as_array().unwrap().len(), 0, "{mlist}");

    // Passing `--chat chat_you_ana --owner-chat alias_you_ana` resolves via `chat show` to the same 1:1 chat/peer -> `unsafe_owner_chat`!
    let (alias_ok, alias_err) = rig.pls_raw(
        "you",
        &[
            "--chat",
            "chat_you_ana",
            "--owner-chat",
            "alias_you_ana",
            "fund",
            "--escrow",
            &escrow_id,
        ],
    );
    assert!(!alias_ok);
    assert!(alias_err["error"]
        .as_str()
        .unwrap()
        .contains("unsafe_owner_chat"));
}
