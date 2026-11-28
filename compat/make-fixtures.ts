// Builds what the pls-bjp web app produces, with fixed test keys, so the Rust
// tests can check the CLI reads it. Mirrors contract/create/5 (request),
// contract/join (contract, signature, approval) and exportContract.
//
// Usage: npx tsx make-fixtures.ts <out-dir>
// The keys are public test keys. Never use them for real funds.

import { writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import multisigGen from "pls-bitcoin-lib";
import * as ecpairLib from "ecpair";
import * as ecc from "tiny-secp256k1";
import { finalizeEvent, getPublicKey, nip04 } from "nostr-tools";
import { z } from "zod";

const PubkeysSchema = z
  .object({
    clients: z.array(z.string()).min(2),
    arbitrators: z.array(z.string()).min(1),
  })
  .catchall(z.array(z.string()).min(1));

const collateralSchema = z.object({
  network: z.literal("bitcoin_testnet"),
  arbitratorsQuorum: z.number(),
  multisigAddress: z.string(),
  pubkeys: PubkeysSchema,
  type: z.literal("taproot-v0"),
});

const contractSchema = z
  .object({
    collateral: z.discriminatedUnion("network", [collateralSchema]),
    communication: z.discriminatedUnion("type", [
      z.object({ type: z.literal("nostr"), identifiers: PubkeysSchema }),
    ]),
    document: z.object({ fileHash: z.string(), pubkeys: PubkeysSchema }),
    version: z.literal(0),
  })
  .merge(z.object({ signatures: z.record(z.string()) }));

const factory =
  ecpairLib.ECPairFactory ??
  (ecpairLib as unknown as { default: typeof ecpairLib.ECPairFactory }).default;
const ECPair = factory(ecc);

const out = process.argv[2];
const sha = (s: string | Buffer): Buffer => createHash("sha256").update(s).digest();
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

const hashFromJSON = (obj: unknown): Buffer =>
  sha(Buffer.from(JSON.stringify(sortObjectProperties(obj))));

function tweak(pubkey: string, fileHash: string): string {
  const t = ecc.xOnlyPointAddTweak(
    Buffer.from(pubkey, "hex"),
    Buffer.from(fileHash, "hex")
  );
  if (!t) throw new Error("Cannot tweak pubkey");
  return Buffer.concat([
    Buffer.from([t.parity ? 0x02 : 0x03]),
    Buffer.from(t.xOnlyPubkey),
  ]).toString("hex");
}

const names = ["alice", "bob", "arb1", "arb2"] as const;
const sk = Object.fromEntries(
  names.map((n) => [n, sha("pls-agent test key " + n)])
) as Record<(typeof names)[number], Buffer>;
const pk = Object.fromEntries(
  names.map((n) => [n, getPublicKey(sk[n])])
) as Record<(typeof names)[number], string>;

const fileHash = sha("PLS test document\n").toString("hex");
const clients = [pk.alice, pk.bob];
const arbitrators = [pk.arb1, pk.arb2];
const network = "bitcoin_testnet";
const created_at = 1764000000;

const oneTime = sha("pls-agent test one-time key");
const oneTimeHex = Buffer.from(oneTime).toString("hex");
const oneTimePub = getPublicKey(oneTime);
const payload = {
  arbitratorPubkeys: arbitrators,
  arbitratorsQuorum: 1,
  clientPubkeys: clients,
  fileHash,
  network,
};
const content = await nip04.encrypt(
  oneTimeHex,
  oneTimePub,
  JSON.stringify(payload)
);
const parties = [...clients, ...arbitrators];
const secretTags = await Promise.all(
  parties.map(async (p) => [
    "secret",
    tweak(p, fileHash),
    await nip04.encrypt(oneTimeHex, p, oneTimeHex),
  ])
);
const request = finalizeEvent(
  {
    kind: 1970,
    created_at,
    content,
    tags: [...parties.map((p) => ["h", tweak(p, fileHash)]), ...secretTags],
  },
  oneTime
);

const multisigAddress = multisigGen
  .createMultisig({
    parts: clients.map((p) => Uint8Array.from(Buffer.from("02" + p, "hex"))),
    arbitrators: arbitrators.map((p) =>
      Uint8Array.from(Buffer.from("02" + p, "hex"))
    ),
    quorum: 1,
    network: "testnet",
    internalPubkey,
  })
  .address();

const keys = { clients, arbitrators };
const unsigned = {
  collateral: {
    arbitratorsQuorum: 1,
    multisigAddress,
    network,
    pubkeys: keys,
    type: "taproot-v0" as const,
  },
  communication: { identifiers: keys, type: "nostr" as const },
  document: { pubkeys: keys, fileHash },
  version: 0 as const,
};
const digest = hashFromJSON(unsigned);
const signatures: Record<string, string> = {};
for (const n of [...names].sort((a, b) => (pk[a] < pk[b] ? -1 : 1))) {
  signatures[pk[n]] = Buffer.from(
    ECPair.fromPrivateKey(sk[n]).signSchnorr(digest)
  ).toString("hex");
}

const approvalPayload = JSON.stringify({
  signature: signatures[pk.bob],
  fileHash,
});
const approval = finalizeEvent(
  {
    kind: 1971,
    created_at,
    content: await nip04.encrypt(
      Buffer.from(sk.bob).toString("hex"),
      pk.alice,
      approvalPayload
    ),
    tags: [
      ["h", tweak(pk.alice, fileHash)],
      ["d", request.id],
    ],
  },
  sk.bob
);

const write = (f: string, v: unknown): void =>
  writeFileSync(`${out}/${f}`, JSON.stringify(v, null, 4) + "\n");

write("keys.json", {
  note: "Public test keys. Never use for real funds.",
  secrets: Object.fromEntries(
    names.map((n) => [n, Buffer.from(sk[n]).toString("hex")])
  ),
  pubkeys: pk,
});
write("request.json", request);
write("approval_bob_to_alice.json", approval);
write("contract.json", { ...unsigned, signatures });
writeFileSync(
  `${out}/contract_export.json`,
  JSON.stringify(
    contractSchema.parse({ ...unsigned, privateBlindingKey: "x", signatures }),
    null,
    4
  )
);
write("expected.json", {
  fileHash,
  digest: digest.toString("hex"),
  multisigAddress,
});
console.log("fixtures written to", out);
