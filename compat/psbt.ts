// Runs the web app's spend code (multisig/start and multisig/continue, bitcoin
// branch) on a contract, so the Rust CLI can be checked against it.
//
//   npx tsx psbt.ts start <contract.json> <nsec> <esplora-url> <rest-to-address> <fee-sats> <out.json>
//   npx tsx psbt.ts sign  <contract.json> <nsec> <in.json> <out.json>
// `sign` prints the final transaction hex when one fully signed path is left.

import { readFileSync, writeFileSync } from "node:fs";
import multisigGen from "pls-bitcoin-lib";
import * as ecpairLib from "ecpair";
import * as ecc from "tiny-secp256k1";
import * as bitcoin from "bitcoinjs-lib";
import { nip19 } from "nostr-tools";

interface ContractFile {
  collateral: {
    network: string;
    arbitratorsQuorum: number;
    multisigAddress: string;
    pubkeys: {
      clients: string[];
      arbitrators: string[];
    };
  };
}

interface EsploraUtxo {
  txid: string;
  vout: number;
  value: number;
}

interface PsbtMeta {
  psbtHex: string;
  pubkeys: string[];
}

bitcoin.initEccLib(ecc);
const factory =
  ecpairLib.ECPairFactory ??
  (ecpairLib as unknown as { default: typeof ecpairLib.ECPairFactory }).default;
const ECPair = factory(ecc);

const internalPubkey = Uint8Array.from(
  Buffer.from(
    "0250929b74c1a04954b78b4b6035e97a5e078a5a0f28ec96d547bfee9ace803ac0",
    "hex"
  )
);
const [mode, contractPath, nsec, ...rest] = process.argv.slice(2);
const contract = JSON.parse(readFileSync(contractPath, "utf8")) as ContractFile;
const sk = Buffer.from(nip19.decode(nsec).data as Uint8Array);
const regtest = contract.collateral.network === "bitcoin_regtest";
const network = regtest
  ? bitcoin.networks.regtest
  : contract.collateral.network === "bitcoin"
  ? bitcoin.networks.bitcoin
  : bitcoin.networks.testnet;

const signer = ECPair.fromPrivateKey(sk, { network });
const pubkey = Buffer.from(signer.publicKey).subarray(1).toString("hex");

if (mode === "start") {
  const [esplora, restTo, feeSats, out] = rest;
  const utxos = (await (
    await fetch(`${esplora}/address/${contract.collateral.multisigAddress}/utxo`)
  ).json()) as EsploraUtxo[];
  const total = utxos.reduce((a, u) => a + u.value, 0);
  const multisig = multisigGen.createMultisig({
    parts: contract.collateral.pubkeys.clients.map((p) =>
      Uint8Array.from(Buffer.from("02" + p, "hex"))
    ),
    arbitrators: contract.collateral.pubkeys.arbitrators.map((p) =>
      Uint8Array.from(Buffer.from("02" + p, "hex"))
    ),
    quorum: contract.collateral.arbitratorsQuorum,
    internalPubkey,
    network: regtest
      ? "regtest"
      : contract.collateral.network === "bitcoin"
      ? "bitcoin"
      : "testnet",
  });
  const possible = multisig
    .scripts()
    .filter(({ combination }: { combination: Uint8Array[] }) =>
      combination.some((k) => Buffer.from(k).toString("hex") === "02" + pubkey)
    );
  const metas: PsbtMeta[] = [];
  for (const script of possible) {
    const raw = multisig.startTxSpending({
      redeemScript: script.leaf,
      utxos: utxos.map((u) => ({
        txid: Uint8Array.from(Buffer.from(u.txid, "hex")),
        vout: u.vout,
        value: BigInt(u.value),
      })),
      outs: [{ address: restTo, value: BigInt(total - Number(feeSats)) }],
      lockTime: undefined,
    });
    const psbt = bitcoin.Psbt.fromBuffer(Buffer.from(raw));
    await psbt.signAllInputsAsync(signer);
    metas.push({
      psbtHex: psbt.toHex(),
      pubkeys: script.combination.map((k: Uint8Array) =>
        Buffer.from(k).toString("hex")
      ),
    });
  }
  writeFileSync(out, JSON.stringify(metas));
  console.log(`started ${metas.length} PSBTs`);
} else if (mode === "sign") {
  const [inPath, out] = rest;
  const metas = JSON.parse(readFileSync(inPath, "utf8")) as PsbtMeta[];
  const signed: PsbtMeta[] = [];
  for (const m of metas.filter(({ pubkeys }) =>
    pubkeys.includes("02" + pubkey)
  )) {
    const psbt = bitcoin.Psbt.fromHex(m.psbtHex, { network });
    await psbt.signAllInputsAsync(signer);
    signed.push({ ...m, psbtHex: psbt.toHex() });
  }
  writeFileSync(out, JSON.stringify(signed));
  if (signed.length === 1) {
    const psbt = bitcoin.Psbt.fromHex(signed[0].psbtHex, { network });
    psbt.finalizeAllInputs();
    console.log(psbt.extractTransaction().toHex());
  } else {
    console.log(`signed ${signed.length} PSBTs, not final`);
  }
}
