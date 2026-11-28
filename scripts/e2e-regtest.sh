#!/usr/bin/env bash
# End-to-end test on a local regtest chain (nigiri) and a local Nostr relay.
# Needs: nigiri running (`nigiri start`), and a Nostr relay URL in PLS_RELAYS.
# Uses nigiri's bitcoind (via `nigiri rpc`) as faucet and miner, and its
# electrs REST API (port 30000) as the Esplora endpoint.
# Usage: PLS_RELAYS=ws://127.0.0.1:PORT scripts/e2e-regtest.sh [work-dir]
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q
PLS="$PWD/target/debug/pls"
W="${1:-$(mktemp -d)}"; mkdir -p "$W"
export PLS_ESPLORA="${PLS_ESPLORA:-http://localhost:30000}"
NET=bitcoin_regtest
: "${PLS_RELAYS:?set PLS_RELAYS to a local relay}"

as() { local who=$1; shift; PLS_HOME="$W/$who" "$PLS" --json "$@"; }
field() { python3 -c "import sys,json; d=json.load(sys.stdin); print(d$1)"; }
MINER=bcrt1pd0anc985fhvg4g27jf9p792q6tgrmuh67tlyupx6y08re4xlhs0q7027nr
mine() {
  nigiri rpc generatetoaddress "${1:-1}" "$MINER" >/dev/null
  local want; want=$(nigiri rpc getblockcount | tr -dc 0-9)
  for _ in $(seq 1 60); do [ "$(curl -s "$PLS_ESPLORA/blocks/tip/height")" = "$want" ] && sleep 1 && return; sleep 1; done
  echo "electrs did not catch up"; exit 1
}
faucet() { nigiri rpc sendtoaddress "$1" "$2" >/dev/null; }
check() { if [ "$1" = "$2" ]; then echo "PASS $3"; else echo "FAIL $3: got '$1' want '$2'"; exit 1; fi; }

for p in alice bob arb1 arb2 arb3; do as $p keys new >/dev/null; done
npub() { as $1 keys show | field "['npub']"; }
addr() { as $1 wallet address --network $NET | field "['address']"; }

echo "== fund wallets"
for p in alice bob; do faucet "$(addr $p)" 0.02; done
mine 1
check "$(as alice wallet balance --network $NET | field "['confirmed_sats']")" 2000000 "alice wallet funded"

# ---------- scenario 1: settle by agreement (2 clients, 1 arbitrator) ----------
echo "== scenario 1: settle"
echo "Alice pays Bob 300000 sats for a logo. Each locks 500000 sats." > "$W/deal1.txt"
REQ=$(as alice contract request --document "$W/deal1.txt" --client "$(npub alice)" --client "$(npub bob)" \
      --arbitrator "$(npub arb1)" --quorum 1 --network $NET | field "['event_id']")
for p in alice bob arb1; do as $p contract approve --event "$REQ" --document "$W/deal1.txt" >/dev/null; done
as alice contract fetch --event "$REQ" --document "$W/deal1.txt" --out "$W/c1.json" | field "['verification']['complete']" | grep -q True && echo "PASS contract 1 fully signed"
for p in bob arb1; do cp "$W/c1.json" "$W/$p-c1.json"; done

PREV=$(as alice collateral deposit "$W/c1.json" --amount 500000 | field "['broadcast']")
check "$PREV" False "deposit without --confirm is only a preview"
as alice collateral deposit "$W/c1.json" --amount 500000 --confirm >/dev/null
as bob collateral deposit "$W/bob-c1.json" --amount 500000 --confirm >/dev/null
mine 1
check "$(as alice collateral status "$W/c1.json" | field "['confirmed_sats']")" 1000000 "collateral holds 1000000"
echo "A second deal, same people." > "$W/deal1b.txt"
SHARED=$(as alice contract request --document "$W/deal1b.txt" --client "$(npub alice)" --client "$(npub bob)" \
      --arbitrator "$(npub arb1)" --quorum 1 --network $NET || true)
echo "$SHARED" | grep -q "already holds 1000000 sats" && echo "PASS second contract on the same funded address is refused"

# Job done: Bob gets his 500000 back plus 300000; Alice gets 200000 back.
as alice spend start "$W/c1.json" --pay "$(addr alice):200000" --rest-to "$(addr bob)" --fee-rate 2 --confirm >/dev/null
# The arbitrator could also complete it (path alice + arb1); a preview publishes nothing.
check "$(as arb1 spend sign "$W/arb1-c1.json" | field "['would_complete']")" True "arbitrator preview: alice + arb1 is also a valid path"
check "$(as bob spend list "$W/bob-c1.json" | field "['proposals'].__len__()")" 1 "preview did not publish anything"
OUT=$(as bob spend sign "$W/bob-c1.json" --confirm)
check "$(echo "$OUT" | field "['broadcast']")" True "bob's signature completes and broadcasts the settlement"
mine 1
check "$(as alice collateral status "$W/c1.json" | field "['confirmed_sats']")" 0 "collateral emptied"

# ---------- scenario 1b: settle with files only, no Nostr ----------
echo "== scenario 1b: offline files"
as alice collateral deposit "$W/c1.json" --amount 100000 --confirm >/dev/null
mine 1
as bob spend start "$W/bob-c1.json" --rest-to "$(addr alice)" --fee-rate 2 --out "$W/p.json" --no-publish --confirm >/dev/null
OUT=$(as alice spend sign "$W/c1.json" --file "$W/p.json" --no-publish --confirm)
check "$(echo "$OUT" | field "['broadcast']")" True "file-only settlement broadcasts"
mine 1

# ---------- scenario 2: dispute, 1 client + 2 of 3 arbitrators ----------
echo "== scenario 2: dispute"
echo "Bob delivers a website by Friday. Each locks 300000 sats." > "$W/deal2.txt"
REQ2=$(as bob contract request --document "$W/deal2.txt" --client "$(npub alice)" --client "$(npub bob)" \
      --arbitrator "$(npub arb1)" --arbitrator "$(npub arb2)" --arbitrator "$(npub arb3)" --quorum 2 --network $NET | field "['event_id']")
for p in alice bob arb1 arb2 arb3; do as $p contract approve --event "$REQ2" --document "$W/deal2.txt" >/dev/null; done
as bob contract fetch --event "$REQ2" --document "$W/deal2.txt" --out "$W/c2.json" >/dev/null
for p in alice arb1 arb2 arb3; do cp "$W/c2.json" "$W/$p-c2.json"; done
as alice collateral deposit "$W/alice-c2.json" --amount 300000 --confirm >/dev/null
as bob collateral deposit "$W/c2.json" --amount 300000 --confirm >/dev/null
mine 1

# Bob never delivered. Alice asks for everything; arbitrators agree.
as alice spend start "$W/alice-c2.json" --rest-to "$(addr alice)" --fee-rate 2 --confirm >/dev/null
PATHS=$(as arb1 spend list "$W/arb1-c2.json" | field "['proposals'][0]['summary']['paths'].__len__()")
check "$PATHS" 4 "alice's proposal opens 4 paths (alice+bob, alice+2 of 3 arbitrators)"
OUT=$(as arb1 spend sign "$W/arb1-c2.json" --confirm)
check "$(echo "$OUT" | field "['broadcast']")" False "first arbitrator is not enough"
OUT=$(as arb3 spend sign "$W/arb3-c2.json" --confirm)
check "$(echo "$OUT" | field "['broadcast']")" True "second arbitrator completes and broadcasts"
mine 1
check "$(as alice collateral status "$W/alice-c2.json" | field "['confirmed_sats']")" 0 "dispute collateral paid out"
BAL=$(as alice wallet balance --network $NET | field "['confirmed_sats']")
python3 -c "import sys; b=$BAL; sys.exit(0 if b > 2000000 - 500000 - 300000 + 200000 + 590000 else 1)" && echo "PASS alice received the dispute payout ($BAL sats)"

# ---------- scenario 3: spends mixed with the web app's own code ----------
if [ -d compat/node_modules ]; then
  echo "== scenario 3: web app code interop"
  nsec() { python3 -c "import json;print(json.load(open('$W/$1/identity.json'))['nsec'])"; }
  as alice collateral deposit "$W/c1.json" --amount 150000 --confirm >/dev/null; mine 1
  as bob spend start "$W/bob-c1.json" --rest-to "$(addr bob)" --fee-rate 2 --out "$W/a.json" --no-publish --confirm >/dev/null
  TX=$(npx --prefix compat tsx compat/psbt.ts sign "$W/c1.json" "$(nsec alice)" "$W/a.json" "$W/a2.json")
  TXID=$(curl -s -X POST --data "$TX" "$PLS_ESPLORA/tx")
  check "${#TXID}" 64 "CLI-started spend, finished by the web app's code, is accepted"
  mine 1
  as bob collateral deposit "$W/bob-c1.json" --amount 150000 --confirm >/dev/null; mine 1
  npx --prefix compat tsx compat/psbt.ts start "$W/c1.json" "$(nsec alice)" "$PLS_ESPLORA" "$(addr alice)" 500 "$W/b.json" >/dev/null
  check "$(as bob spend sign "$W/bob-c1.json" --file "$W/b.json" --no-publish --confirm | field "['broadcast']")" True "web-started spend, finished by the CLI, is accepted"
  mine 1
fi

# ---------- reputation ----------
echo "== web of trust"
as alice wot rate --to "$(npub bob)" --text "Did not deliver" --done-business >/dev/null
as arb1 wot rate --to "$(npub bob)" --positive --text "Fair in deal 1" >/dev/null
check "$(as arb2 wot show "$(npub bob)" | field "['negative']")" 1 "bob has one negative rating"
check "$(as arb2 wot show "$(npub bob)" | field "['positive']")" 1 "bob has one positive rating"

# ---------- messages and marketplace ----------
echo "== messages and marketplace"
as alice msg send --to "$(npub bob)" --text "contract attached" --attach "$W/deal1.txt" --attach "$W/c1.json" >/dev/null
GOT=$(as bob msg inbox --from "$(npub alice)" --save-dir "$W/bob-inbox" | field "['messages'][0]['files'][1]")
cmp -s "$GOT" "$W/c1.json" && echo "PASS bob received the contract file byte for byte"
as arb1 market post --type arbitrator --title "Freelance arbitration" --summary "1% fee" --id arb1-svc >/dev/null
check "$(as bob market list --type arbitrator --search freelance | field "['listings'][0]['listing']['id']")" arb1-svc "bob finds arb1 on the market"
as arb1 market close --id arb1-svc >/dev/null
check "$(as bob market list --type arbitrator --by "$(npub arb1)" | field "['listings'].__len__()")" 0 "closed listing is hidden"

echo "all regtest checks passed ($W)"
