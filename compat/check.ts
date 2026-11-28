// Recomputes a contract made by the Rust CLI with the web app's own code:
// - the multisig address with pls-bitcoin-lib (WASM, same call as pls-bjp)
// - the signed digest with hashFromJSON copied from pls-core
// - every signature with ecpair's verifySchnorr (as verifyContract does)
// - the h-tag tweak with tweakPublicKey copied from pls-bjp
// - NIP-04 content of a request event, if one is given
//
// Usage: npx tsx check.ts contract.json [tweaks.json] [request-event.json party-nsec-or-hex]

import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import multisigGen from "pls-bitcoin-lib";
import * as ecpairLib from "ecpair";
import * as ecc from "tiny-secp256k1";
import { nip04, nip19 } from "nostr-tools";

interface PartyKeys {
  clients: string[];
  arbitrators: string[];
}

interface ContractFile {
  collateral: {
    network: string;
    type: string;
    arbitratorsQuorum: number;
    multisigAddress: string;
    pubkeys: PartyKeys;
  };
  communication: unknown;
  document: {
    fileHash: string;
    pubkeys: PartyKeys;
  };
  version: number;
  signatures?: Record<string, string>;
}

interface NostrEvent {
  pubkey: string;
  content: string;
  tags: string[][];
}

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

function sortObjectProperties(obj: unknown): unknown {
  if (obj === null || typeof obj !== "object") return obj;
  if (Array.isArray(obj)) return obj.map(sortObjectProperties);
  const record = obj as Record<string, unknown>;
  const sortedObj: Record<string, unknown> = {};
  for (const key of Object.keys(record).sort()) {
    const value = record[key];
    sortedObj[key] =
      value !== null && typeof value === "object"
        ? sortObjectProperties(value)
        : value;
  }
  return sortedObj;
}

function hashFromJSON(obj: unknown): Buffer {
  return createHash("sha256")
    .update(new Uint8Array(Buffer.from(JSON.stringify(sortObjectProperties(obj)))))
    .digest();
}

function tweakPublicKey(pubkey: Buffer, tweak: Buffer): Buffer {
  const xOnly = pubkey.length === 32 ? pubkey : pubkey.subarray(1, 33);
  const t = ecc.xOnlyPointAddTweak(xOnly, tweak);
  if (!t) throw new Error("Cannot tweak public key");
  return Buffer.concat([
    Buffer.from([t.parity ? 0x02 : 0x03]),
    Buffer.from(t.xOnlyPubkey),
  ]);
}

let failures = 0;
const check = (name: string, ok: boolean, detail = ""): void => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? "  " + detail : ""}`);
  if (!ok) failures++;
};

const contract = JSON.parse(readFileSync(process.argv[2], "utf8")) as ContractFile;
const { collateral, document } = contract;

const ms = multisigGen.createMultisig({
  parts: collateral.pubkeys.clients.map((p) =>
    Uint8Array.from(Buffer.from("02" + p.slice(-64), "hex"))
  ),
  arbitrators: collateral.pubkeys.arbitrators.map((p) =>
    Uint8Array.from(Buffer.from("02" + p.slice(-64), "hex"))
  ),
  quorum: collateral.arbitratorsQuorum,
  network: collateral.network === "bitcoin" ? "bitcoin" : "testnet",
  internalPubkey,
});
check(
  "multisig address",
  ms.address() === collateral.multisigAddress,
  `${ms.address()} vs ${collateral.multisigAddress}`
);

const unsigned = {
  collateral: {
    network: collateral.network,
    type: collateral.type,
    arbitratorsQuorum: collateral.arbitratorsQuorum,
    multisigAddress: collateral.multisigAddress,
    pubkeys: collateral.pubkeys,
  },
  communication: contract.communication,
  document: contract.document,
  version: contract.version,
};
const digest = hashFromJSON(unsigned);
console.log(`digest ${digest.toString("hex")}`);

const signers = [...document.pubkeys.clients, ...document.pubkeys.arbitrators];
for (const pk of signers) {
  const sig = contract.signatures?.[pk];
  if (!sig) {
    console.log(`skip signature ${pk.slice(0, 8)} (not signed)`);
    continue;
  }
  const kp = ECPair.fromPublicKey(Buffer.from("02" + pk, "hex"));
  check(
    `signature ${pk.slice(0, 8)}`,
    kp.verifySchnorr(digest, Buffer.from(sig, "hex"))
  );
}

if (process.argv[3]) {
  const expected = JSON.parse(
    readFileSync(process.argv[3], "utf8")
  ) as Record<string, string>;
  for (const [pk, tweaked] of Object.entries(expected)) {
    const t = tweakPublicKey(
      Buffer.from("02" + pk, "hex"),
      Buffer.from(document.fileHash, "hex")
    ).toString("hex");
    check(`tweak ${pk.slice(0, 8)}`, t === tweaked, `${t} vs ${tweaked}`);
  }
}

if (process.argv[4]) {
  const ev = JSON.parse(readFileSync(process.argv[4], "utf8")) as NostrEvent;
  const arg = process.argv[5];
  const sk = arg.startsWith("nsec1")
    ? Buffer.from(nip19.decode(arg).data as Uint8Array).toString("hex")
    : arg;
  const me = Buffer.from(ECPair.fromPrivateKey(Buffer.from(sk, "hex")).publicKey)
    .subarray(1)
    .toString("hex");
  const myTweak = tweakPublicKey(
    Buffer.from("02" + me, "hex"),
    Buffer.from(document.fileHash, "hex")
  ).toString("hex");
  check(
    "request has my h tag",
    ev.tags.some((t) => t[0] === "h" && t[1] === myTweak)
  );
  const secretTag = ev.tags.find((t) => t[0] === "secret" && t[1] === myTweak);
  if (!secretTag) throw new Error("Missing secret tag for party");
  const oneTime = await nip04.decrypt(sk, ev.pubkey, secretTag[2]);
  const payload = JSON.parse(
    await nip04.decrypt(oneTime, ev.pubkey, ev.content)
  ) as { fileHash: string; arbitratorsQuorum: number };
  check(
    "request payload decrypts",
    payload.fileHash === document.fileHash &&
      payload.arbitratorsQuorum === collateral.arbitratorsQuorum
  );
}

console.log(failures ? `${failures} check(s) failed` : "all checks passed");
process.exit(failures ? 1 : 0);
