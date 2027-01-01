"""Frozen, independently scored holdouts for selective Code Mode adoption."""
import json
import random


TASKS = ("lookup", "manifest", "mixed", "revisions", "threshold")


def fixture(seed, task):
    rng = random.Random(seed)
    files = {}
    live = sorted(rng.sample(range(88), 17))
    lanes = ("quarry", "spiral", "shelf")
    wanted = rng.choice(lanes)
    district_totals = [0] * 12
    total = 0
    count = 0
    manifest = []
    paths = []
    for i in range(88):
        path = f"zones/{i % 7:02}/shift {i:03}.log"
        paths.append(path)
        manifest.append({"path": path, "active": i in live, "source": "primary"})
        lines = []
        for _ in range(rng.randint(76, 95)):
            state = rng.choice(("posted", "posted", "pending", None))
            lane = rng.choice(lanes)
            value = rng.randint(-950, 5500)
            row = {"id": rng.getrandbits(43), "lane": lane, "units": value}
            if task == "threshold":
                district = row["id"] % len(district_totals)
                row["district"] = district
                if state == "posted":
                    district_totals[district] += value
            if state is not None:
                row["state"] = state
            lines += [f"DIAG {rng.randbytes(48).hex()}",
                      "ENTRY " + json.dumps(row, sort_keys=bool(rng.randrange(2)))]
            if rng.randrange(9) == 0:
                lines.append("REPLAY " + json.dumps(row))
            if state == "posted" and ((task == "manifest" and i in live) or
                                       (task == "mixed" and lane == wanted)):
                count += 1
                total += value
        files[path] = "\n".join(lines) + "\n"
    # Archive mirrors deliberately match by basename and row schema.
    for src in rng.sample(paths, 14):
        files["archive/" + src] = files[src]
    rng.shuffle(manifest)
    files["dispatch/roster.ndjson"] = "".join("ROUTE " + json.dumps(r) + "\n" for r in manifest)
    files["dispatch/previous.ndjson"] = files["dispatch/roster.ndjson"].replace("true", "false")
    if task == "lookup":
        count, total = rng.randint(2, 45), rng.randint(267, 5208)
        files["handover/current.txt"] = f"previous count 3 total -1\nFINAL count={count} total={total}\n"
        files["archive/handover/current.txt"] = "FINAL count=7 total=-62\n"
        prompt = "What are the FINAL count and total in handover/current.txt?"
    elif task == "manifest":
        prompt = ("dispatch/roster.ndjson has ROUTE records. Use only the paths with active=true. "
                  "In those logs, count the ENTRY records whose state is posted and sum their signed units.")
    elif task == "mixed":
        prompt = (f"Across the logs below zones/ only, count ENTRY records with lane={wanted} and "
                  "state=posted, and sum their signed units. Other record types can repeat entries.")
    elif task == "threshold":
        threshold = 720_000
        qualifying = [amount for amount in district_totals if amount > threshold]
        count, total = len(qualifying), sum(qualifying)
        prompt = ("Across zones/ logs only, use only posted ENTRY records. Add their signed units by district. "
                  f"Count districts whose sum is strictly greater than {threshold}, and total those sums.")
    elif task == "revisions":
        # Independent source of truth is the final per-ticket state; shuffle the
        # generated history afterwards, so chronological file order is misleading.
        count, total = 0, 0
        batches = [[] for _ in range(12)]
        for ticket in range(63):
            revisions = rng.randint(2, 5)
            for revision in range(1, revisions + 1):
                row = {"ticket": f"T{ticket:03}", "rev": revision, "open": rng.choice((True, False)),
                       "amount": rng.randint(-300, 1300)}
                line = "UPDATE " + json.dumps(row)
                rng.choice(batches).append(line)
                if rng.randrange(4) == 0:
                    rng.choice(batches).append(line)
                if revision == revisions and row["open"]:
                    count += 1
                    total += row["amount"]
        for i, batch in enumerate(batches):
            rng.shuffle(batch)
            files[f"changes/{i:02}.journal"] = "\n".join(batch) + "\n"
        prompt = ("Across changes/*.journal, resolve each ticket's latest UPDATE by highest integer rev. "
                  "Identical retries may appear in different files. Count tickets whose latest open is true "
                  "and sum their latest signed amount.")
    else:
        raise ValueError(f"Unknown holdout task {task}")
    prompt += " Return only a JSON object with integer count and total."
    return files, prompt, {"count": count, "total": total}


def scope_files(files, task):
    """Files containing information required for the answer; archive copies never qualify."""
    if task == "lookup":
        return ["handover/current.txt"]
    if task == "manifest":
        index = "dispatch/roster.ndjson"
        routes = [json.loads(line.removeprefix("ROUTE ")) for line in files[index].splitlines()]
        return [index, *(r["path"] for r in routes if r["active"])]
    if task == "revisions":
        return [p for p in files if p.startswith("changes/")]
    return [p for p in files if p.startswith("zones/")]
