//! Values computed with the web app's own JavaScript libraries
//! (pls-bitcoin-lib 0.4.1 WASM, tiny-secp256k1). If these fail, the CLI no
//! longer interoperates with pls-bjp. See compat/README.md to regenerate.

use pls_core::contract::{Contract, NewContract, UnsignedContract};
use pls_core::hash::hash_bytes;
use pls_core::keys::{encode_hex, pubkey_of, tweak_contract_pubkey};
use pls_core::multisig;
use pls_core::nostr::prelude::Keys;
use pls_core::protocol::{build_approvals, build_request, open_approval, open_request};

const CLIENTS: [&str; 2] = [
    "b55f16363d70ae5034cc39554e8ce151254ab380bed2029cc7344807c22e6c1b",
    "8677177e7ce4f8090f07661ac39636e4ea921bf28f7e45ba24dcf6ea56aa5f97",
];
const ARBITRATORS: [&str; 2] = [
    "017f1ce0d34892be7e930c8eea77f54ce300386dea5e883bf1da60f47d64f547",
    "af0c7e8b8cf586f762ce1377a51fc6b7228a9caed4a5dcb43b180acf6824f7c9",
];
const DOC: &[u8] = b"PLS test document\n";

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn multisig_address_matches_web_app() {
    assert_eq!(
        multisig::address(&s(&CLIENTS), &s(&ARBITRATORS), 1, "bitcoin_testnet").unwrap(),
        "tb1pyn4575t7s3x4w0g5xzyrd857ty687sdfzy0rkcg4dwtwm2x2mmesttetsu"
    );
    assert_eq!(
        multisig::address(&s(&CLIENTS), &s(&ARBITRATORS), 2, "bitcoin").unwrap(),
        "bc1p0nhum0qksu4ryzq7z03vgvf3hth0j4r8yhtgpcmma8ms704f97wqavynqy"
    );
}

#[test]
fn tweak_matches_web_app() {
    let fh = encode_hex(&hash_bytes(DOC));
    assert_eq!(
        fh,
        "2af0626b060567c52ecbaa98afd0c45d70c320b21409d520c7e3690242a8432e"
    );
    let expected = [
        "0360b378310df6fdfc59e43c3c8777b1f18a9cbd5daf3a3e1c60f8a21747ada8ee",
        "025b624fa4c82c93ae650353c25e45e9c1292ceca5c511f2b5ce6a985d150b1f36",
        "02124e4c4fd27d6269b0cafe03b650ffab185bf21588fda48544abe010547e7240",
        "0254c6e43e31292aca2f951b3ad163346363a46f8304c0509176c80c3382882082",
    ];
    for (pk, want) in CLIENTS.iter().chain(ARBITRATORS.iter()).zip(expected) {
        assert_eq!(tweak_contract_pubkey(&fh, pk).unwrap(), want);
    }
}

/// Full flow between four generated keys: request, open, sign, approve, verify.
#[test]
fn request_sign_approve_roundtrip() {
    let people: Vec<Keys> = (0..4).map(|_| Keys::generate()).collect();
    let hex: Vec<String> = people.iter().map(|k| k.public_key().to_hex()).collect();
    let fh = encode_hex(&hash_bytes(DOC));

    let contract = UnsignedContract::new(NewContract {
        file_hash: fh.clone(),
        clients: hex[0..2].to_vec(),
        arbitrators: hex[2..4].to_vec(),
        quorum: 1,
        network: "bitcoin_testnet".into(),
    })
    .unwrap();

    let request = build_request(&contract).unwrap();
    let mut file = Contract {
        body: contract.clone(),
        signatures: Default::default(),
    };

    for me in &people {
        let opened = open_request(&request, me, &fh).unwrap();
        assert_eq!(opened, contract, "every party rebuilds the same contract");

        let (who, sig) = opened.sign(&me.secret_key().to_secret_bytes()).unwrap();
        assert_eq!(who, pubkey_of(&me.secret_key().to_secret_bytes()).unwrap());

        // Each approval is readable by its recipient and carries the signature.
        for (party, event) in build_approvals(me, &request.id.to_hex(), &opened, &sig).unwrap() {
            let receiver = &people[hex.iter().position(|h| *h == party).unwrap()];
            assert_eq!(
                open_approval(&event, receiver, &fh),
                Some((who.clone(), sig.clone()))
            );
        }
        file.signatures.insert(who, sig);
    }

    let v = file.verify(Some(&fh)).unwrap();
    assert!(v.valid && v.complete, "{:?}", v.problems);

    // A different document cannot open the request.
    let other = encode_hex(&hash_bytes(b"another document"));
    assert!(open_request(&request, &people[0], &other).is_err());
    // An outsider cannot open it either.
    assert!(open_request(&request, &Keys::generate(), &fh).is_err());
}

#[test]
fn tampered_contract_fails_verification() {
    let k = Keys::generate();
    let mut file = Contract {
        body: UnsignedContract::new(NewContract {
            file_hash: encode_hex(&hash_bytes(DOC)),
            clients: vec![k.public_key().to_hex(), CLIENTS[1].into()],
            arbitrators: s(&ARBITRATORS),
            quorum: 1,
            network: "bitcoin_testnet".into(),
        })
        .unwrap(),
        signatures: Default::default(),
    };
    let (who, sig) = file.body.sign(&k.secret_key().to_secret_bytes()).unwrap();
    file.signatures.insert(who, sig);
    file.body.collateral.arbitrators_quorum = 2;

    let v = file.verify(None).unwrap();
    assert!(!v.valid);
    assert!(!v.multisig_address_ok);
    assert_eq!(v.invalid.len(), 1);
}

// ---- Web app to CLI: fixtures built by compat/make-fixtures.mjs ----

mod from_web {
    use pls_core::contract::Contract;
    use pls_core::keys::{encode_hex, verify_digest};
    use pls_core::nostr::prelude::{Event, Keys};
    use pls_core::protocol::{open_approval, open_request};
    use serde_json::Value;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/web/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn json(name: &str) -> Value {
        serde_json::from_str(&fixture(name)).unwrap()
    }

    fn keys(name: &str) -> Keys {
        Keys::parse(json("keys.json")["secrets"][name].as_str().unwrap()).unwrap()
    }

    #[test]
    fn every_party_opens_a_web_request() {
        let request: Event = serde_json::from_str(&fixture("request.json")).unwrap();
        let expected = json("expected.json");
        let fh = expected["fileHash"].as_str().unwrap();
        let web_contract = Contract::from_json(&fixture("contract.json")).unwrap();

        for who in ["alice", "bob", "arb1", "arb2"] {
            let c = open_request(&request, &keys(who), fh).unwrap();
            assert_eq!(
                c, web_contract.body,
                "{who} rebuilds the web app's contract"
            );
            assert_eq!(
                encode_hex(&c.digest().unwrap()),
                expected["digest"].as_str().unwrap()
            );
        }
    }

    #[test]
    fn reads_a_web_approval() {
        let approval: Event = serde_json::from_str(&fixture("approval_bob_to_alice.json")).unwrap();
        let expected = json("expected.json");
        let fh = expected["fileHash"].as_str().unwrap();
        let (signer, sig) =
            open_approval(&approval, &keys("alice"), fh).expect("alice can read it");
        assert_eq!(signer, keys("bob").public_key().to_hex());

        let digest: [u8; 32] =
            pls_core::keys::decode_hex32(expected["digest"].as_str().unwrap()).unwrap();
        assert!(verify_digest(&signer, &digest, &sig));
        assert!(
            open_approval(&approval, &keys("arb1"), fh).is_none(),
            "only the recipient can read it"
        );
    }

    #[test]
    fn verifies_a_contract_signed_by_the_web_app() {
        let c = Contract::from_json(&fixture("contract.json")).unwrap();
        let v = c
            .verify(Some(json("expected.json")["fileHash"].as_str().unwrap()))
            .unwrap();
        assert!(v.valid && v.complete, "{:?}", v.problems);
        assert_eq!(v.signed.len(), 4);
    }

    #[test]
    fn writes_the_same_file_as_the_web_export() {
        let web = fixture("contract_export.json");
        let c = Contract::from_json(&web).unwrap();
        assert_eq!(
            c.to_file_string().unwrap(),
            web,
            "spend requests are found by this file's hash"
        );
    }
}

// ---- Spending the collateral (offline: structure and safety checks) ----

mod spending {
    use pls_core::contract::{NewContract, UnsignedContract};
    use pls_core::keys::encode_hex;
    use pls_core::nostr::prelude::Keys;
    use pls_core::spend::{self, Plan};
    use pls_core::wallet::{self, Utxo};

    struct Setup {
        people: Vec<Keys>,
        contract: UnsignedContract,
        utxos: Vec<Utxo>,
    }

    fn setup(arbitrators: usize, quorum: u32) -> Setup {
        let people: Vec<Keys> = (0..2 + arbitrators).map(|_| Keys::generate()).collect();
        let hex: Vec<String> = people.iter().map(|k| k.public_key().to_hex()).collect();
        let contract = UnsignedContract::new(NewContract {
            file_hash: encode_hex(&[7u8; 32]),
            clients: hex[..2].to_vec(),
            arbitrators: hex[2..].to_vec(),
            quorum,
            network: "bitcoin_regtest".into(),
        })
        .unwrap();
        let utxos = vec![Utxo {
            txid: "11".repeat(32),
            vout: 0,
            value: 1_000_000,
        }];
        Setup {
            people,
            contract,
            utxos,
        }
    }

    fn secret(k: &Keys) -> [u8; 32] {
        k.secret_key().to_secret_bytes()
    }

    fn plan_to(k: &Keys) -> Plan {
        let a = wallet::address(&secret(k), "bitcoin_regtest").unwrap();
        Plan {
            pay: vec![],
            rest_to: Some(a),
            fee_rate: 2.0,
            lock_time: None,
            max_fee_percent: spend::DEFAULT_MAX_FEE_PERCENT,
        }
    }

    #[test]
    fn settle_needs_both_clients() {
        let s = setup(1, 1);
        let metas = spend::start(
            &s.contract,
            &secret(&s.people[0]),
            &s.utxos,
            &plan_to(&s.people[1]),
        )
        .unwrap();
        assert_eq!(
            metas.len(),
            2,
            "client 0 is in: both clients, client 0 + arbitrator"
        );
        assert!(
            spend::finalize(&s.contract, &metas).is_err(),
            "not final with one signature"
        );

        let done = spend::continue_sign(
            &s.contract,
            &secret(&s.people[1]),
            &metas,
            spend::DEFAULT_MAX_FEE_PERCENT,
        )
        .unwrap();
        assert_eq!(done.len(), 1);
        assert!(spend::summarize(&s.contract, &done).unwrap().complete);
        let tx = spend::finalize(&s.contract, &done).unwrap();
        assert_eq!(
            tx.input[0].witness.len(),
            4,
            "two signatures, script, control block"
        );
    }

    #[test]
    fn dispute_two_of_three_arbitrators() {
        let s = setup(3, 2);
        let metas = spend::start(
            &s.contract,
            &secret(&s.people[0]),
            &s.utxos,
            &plan_to(&s.people[0]),
        )
        .unwrap();
        assert_eq!(metas.len(), 4);
        let after_a1 = spend::continue_sign(
            &s.contract,
            &secret(&s.people[2]),
            &metas,
            spend::DEFAULT_MAX_FEE_PERCENT,
        )
        .unwrap();
        assert_eq!(after_a1.len(), 2);
        assert!(!spend::summarize(&s.contract, &after_a1).unwrap().complete);
        let after_a3 = spend::continue_sign(
            &s.contract,
            &secret(&s.people[4]),
            &after_a1,
            spend::DEFAULT_MAX_FEE_PERCENT,
        )
        .unwrap();
        assert!(spend::summarize(&s.contract, &after_a3).unwrap().complete);
        assert_eq!(
            spend::finalize(&s.contract, &after_a3).unwrap().input[0]
                .witness
                .len(),
            5
        );
    }

    #[test]
    fn refuses_outsiders_and_tampering() {
        let s = setup(1, 1);
        let outsider = Keys::generate();
        assert!(spend::start(
            &s.contract,
            &secret(&outsider),
            &s.utxos,
            &plan_to(&outsider)
        )
        .is_err());

        let mut metas = spend::start(
            &s.contract,
            &secret(&s.people[0]),
            &s.utxos,
            &plan_to(&s.people[0]),
        )
        .unwrap();
        // A proposal from a different contract (other keys) must be refused.
        let other = setup(1, 1);
        let foreign = spend::start(
            &other.contract,
            &secret(&other.people[0]),
            &other.utxos,
            &plan_to(&other.people[0]),
        )
        .unwrap();
        assert!(spend::continue_sign(
            &s.contract,
            &secret(&s.people[1]),
            &foreign,
            spend::DEFAULT_MAX_FEE_PERCENT
        )
        .is_err());

        // PSBTs that pay different outputs must be refused.
        let different = spend::start(
            &s.contract,
            &secret(&s.people[0]),
            &s.utxos,
            &plan_to(&s.people[1]),
        )
        .unwrap();
        metas[1] = different[1].clone();
        let err = spend::continue_sign(
            &s.contract,
            &secret(&s.people[1]),
            &metas,
            spend::DEFAULT_MAX_FEE_PERCENT,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("different outputs"), "{err}");
    }

    #[test]
    fn refuses_a_huge_fee() {
        let s = setup(1, 1);
        let a = wallet::address(&secret(&s.people[0]), "bitcoin_regtest").unwrap();
        let plan = Plan {
            pay: vec![(a, 100_000)],
            rest_to: None,
            fee_rate: 1.0,
            lock_time: None,
            max_fee_percent: spend::DEFAULT_MAX_FEE_PERCENT,
        };
        let err = spend::start(&s.contract, &secret(&s.people[0]), &s.utxos, &plan)
            .unwrap_err()
            .to_string();
        assert!(err.contains("goes to miners"), "{err}");
    }

    /// A contract of 75,000 sats that pays 50,000 and names no one for the rest.
    fn small_forgotten_output(s: &mut Setup, max_fee_percent: f64) -> Plan {
        s.utxos[0].value = 75_000;
        let a = wallet::address(&secret(&s.people[0]), "bitcoin_regtest").unwrap();
        Plan {
            pay: vec![(a, 50_000)],
            rest_to: None,
            fee_rate: 1.0,
            lock_time: None,
            max_fee_percent,
        }
    }

    #[test]
    fn refuses_a_forgotten_output_on_a_small_contract() {
        let mut s = setup(1, 1);
        let plan = small_forgotten_output(&mut s, spend::DEFAULT_MAX_FEE_PERCENT);
        let err = spend::start(&s.contract, &secret(&s.people[0]), &s.utxos, &plan)
            .unwrap_err()
            .to_string();
        assert!(err.contains("33.3% of the collateral"), "{err}");
        assert!(err.contains("goes to miners"), "{err}");
    }

    #[test]
    fn the_fee_limit_can_be_raised_and_the_signer_checks_it_too() {
        let mut s = setup(1, 1);
        let plan = small_forgotten_output(&mut s, 50.0);
        let metas = spend::start(&s.contract, &secret(&s.people[0]), &s.utxos, &plan).unwrap();
        let err = spend::continue_sign(
            &s.contract,
            &secret(&s.people[1]),
            &metas,
            spend::DEFAULT_MAX_FEE_PERCENT,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("above the 10% limit"), "{err}");
        assert!(spend::continue_sign(&s.contract, &secret(&s.people[1]), &metas, 50.0).is_ok());
    }

    #[test]
    fn rejects_a_fee_limit_out_of_range() {
        let mut s = setup(1, 1);
        for bad in [0.0, -1.0, 100.5, f64::NAN] {
            let plan = small_forgotten_output(&mut s, bad);
            let err = spend::start(&s.contract, &secret(&s.people[0]), &s.utxos, &plan)
                .unwrap_err()
                .to_string();
            assert!(err.contains("--max-fee-percent must be"), "{bad}: {err}");
        }
    }

    #[test]
    fn refuses_zero_or_sub_relay_fee_when_rest_to_omitted() {
        let mut s = setup(1, 1);
        s.utxos[0].value = 13_500;
        let a = wallet::address(&secret(&s.people[1]), "bitcoin_regtest").unwrap();
        let zero_fee = Plan {
            pay: vec![(a.clone(), 13_500)],
            rest_to: None,
            fee_rate: 1.0,
            lock_time: None,
            max_fee_percent: spend::DEFAULT_MAX_FEE_PERCENT,
        };
        let err = spend::start(&s.contract, &secret(&s.people[0]), &s.utxos, &zero_fee)
            .unwrap_err()
            .to_string();
        assert!(err.contains("minimum network relay fee"), "{err}");
        assert!(err.contains("--rest-to"), "{err}");

        let tiny_fee = Plan {
            pay: vec![(a, 13_490)],
            rest_to: None,
            fee_rate: 1.0,
            lock_time: None,
            max_fee_percent: spend::DEFAULT_MAX_FEE_PERCENT,
        };
        let err = spend::start(&s.contract, &secret(&s.people[0]), &s.utxos, &tiny_fee)
            .unwrap_err()
            .to_string();
        assert!(err.contains("minimum network relay fee"), "{err}");
    }

    #[test]
    fn signet_network_addresses_and_spends_work() {
        let people: Vec<Keys> = (0..3).map(|_| Keys::generate()).collect();
        let hex: Vec<String> = people.iter().map(|k| k.public_key().to_hex()).collect();
        let contract = UnsignedContract::new(NewContract {
            file_hash: encode_hex(&[9u8; 32]),
            clients: hex[..2].to_vec(),
            arbitrators: hex[2..].to_vec(),
            quorum: 1,
            network: "bitcoin_signet".into(),
        })
        .unwrap();
        assert!(contract.collateral.multisig_address.starts_with("tb1p"));
        let addr = wallet::address(&secret(&people[1]), "bitcoin_signet").unwrap();
        assert!(addr.to_string().starts_with("tb1p"));
        let parsed = wallet::parse_address(&addr.to_string(), "bitcoin_signet").unwrap();
        assert_eq!(parsed, addr);

        let utxos = vec![Utxo {
            txid: "22".repeat(32),
            vout: 0,
            value: 50_000,
        }];
        let plan = Plan {
            pay: vec![],
            rest_to: Some(addr),
            fee_rate: 2.0,
            lock_time: None,
            max_fee_percent: spend::DEFAULT_MAX_FEE_PERCENT,
        };
        let metas = spend::start(&contract, &secret(&people[0]), &utxos, &plan).unwrap();
        let done = spend::continue_sign(
            &contract,
            &secret(&people[1]),
            &metas,
            spend::DEFAULT_MAX_FEE_PERCENT,
        )
        .unwrap();
        assert!(spend::finalize(&contract, &done).is_ok());
    }
}
