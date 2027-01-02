"""Independent IFC4 file checker (stage 5 5A-1).

Reads the STEP text with its own reader, separate from the product, and checks:
argument counts, the kind each reference points to, GlobalId format and
duplicates, and both ends of relations. A rule gives a verdict only when its
value is in p-s5-openbim-values.txt (the item number is shown); everything else
it sees is listed as "원문 대조 전" (not checked against the source text) and is
not counted as a violation. Standard library only, no network.

usage: python ifc_check.py FILE.ifc [...]   (prints JSON; exit 1 on a violation)
"""
import json
import re
import sys
from collections import Counter, defaultdict

B64 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$"

# Values file item -> what it fixes. Only these give verdicts.
ARITY = {  # item 7 (quantities), item 8 (port)
    "IFCQUANTITYLENGTH": (5, 7), "IFCQUANTITYAREA": (5, 7), "IFCQUANTITYVOLUME": (5, 7),
    "IFCQUANTITYCOUNT": (5, 7), "IFCQUANTITYWEIGHT": (5, 7), "IFCQUANTITYTIME": (5, 7),
    "IFCDISTRIBUTIONPORT": (10, 8),
}
FLOW_DIRECTION = {"SOURCE", "SINK", "SOURCEANDSINK", "NOTDEFINED"}  # item 9
SYSTEM_ENUM = {"SEWAGE", "FIREPROTECTION", "DOMESTICCOLDWATER", "DOMESTICHOTWATER",
               "EXHAUST", "AIRCONDITIONING", "CHILLEDWATER", "HEATING"}  # item 16 (a part of the list)
SEGMENT_QTO = {"Length", "GrossCrossSectionArea", "NetCrossSectionArea", "OuterSurfaceArea"}  # item 13
NOT_ROOT = ("IFCQUANTITY", "IFCPROPERTYSINGLEVALUE", "IFCPROPERTYENUMERATEDVALUE",
            "IFCPROPERTYLISTVALUE", "IFCPROPERTYBOUNDEDVALUE", "IFCPROPERTYTABLEVALUE",
            "IFCPROPERTYREFERENCEVALUE", "IFCCOMPLEXPROPERTY")


def statements(text):
    """Split at ';' outside strings and comments; line breaks dropped (items 1, 4)."""
    out, cur, i, n = [], [], 0, len(text)
    quoted = False
    while i < n:
        c = text[i]
        if quoted:
            cur.append(c)
            if c == "'":
                if i + 1 < n and text[i + 1] == "'":
                    cur.append("'")
                    i += 1
                else:
                    quoted = False
        elif c == "'":
            quoted = True
            cur.append(c)
        elif c == "/" and text.startswith("/*", i):
            j = text.find("*/", i + 2)
            if j < 0:
                raise ValueError("unclosed comment")
            i = j + 1
        elif c == ";":
            out.append("".join(cur).strip())
            cur = []
        elif c not in "\r\n":
            cur.append(c)
        i += 1
    if quoted:
        raise ValueError("unclosed string")
    if "".join(cur).strip():
        raise ValueError("last statement has no ';'")
    return out


def split_args(s):
    """Top-level arguments of an entity, strings and lists kept whole."""
    out, depth, quoted, start, i = [], 0, False, 0, 0
    while i < len(s):
        c = s[i]
        if quoted:
            if c == "'":
                if i + 1 < len(s) and s[i + 1] == "'":
                    i += 1
                else:
                    quoted = False
        elif c == "'":
            quoted = True
        elif c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
        elif c == "," and depth == 0:
            out.append(s[start:i].strip())
            start = i + 1
        i += 1
    tail = s[start:].strip()
    if tail or out:
        out.append(tail)
    return out


def decode(body):
    """A string body: '' and \\\\, \\X2\\..\\X0\\ (4 hex), \\X4\\..\\X0\\ (8 hex) (items 1, 2).
    Returns (text, problems)."""
    out, probs, i = [], [], 0
    while i < len(body):
        if body.startswith("''", i):
            out.append("'")
            i += 2
        elif body.startswith("\\\\", i):
            out.append("\\")
            i += 2
        elif body.startswith("\\X2\\", i) or body.startswith("\\X4\\", i):
            w = 4 if body[i + 2] == "2" else 8
            j = body.find("\\X0\\", i + 4)
            run = body[i + 4:j] if j >= 0 else ""
            if j < 0 or len(run) % w or not re.fullmatch(r"[0-9A-Fa-f]*", run):
                probs.append("broken \\X%d\\ run" % (w // 4 * 2))
                out.append(body[i])
                i += 1
                continue
            units = [int(run[k:k + w], 16) for k in range(0, len(run), w)]
            if w == 4:
                out.append(b"".join(u.to_bytes(2, "big") for u in units).decode("utf-16-be", "replace"))
            else:
                out.append("".join(chr(u) if u < 0x110000 else "\ufffd" for u in units))
            i = j + 4
        elif body[i] == "\\":
            probs.append("directive not checked (원문 대조 전): " + body[i:i + 4])
            out.append("\\")
            i += 1
        else:
            if ord(body[i]) > 126:
                probs.append("raw non-ASCII character in a string (item 3: 2;1 needs \\X2\\/\\X4\\)")
            out.append(body[i])
            i += 1
    return "".join(out), probs


def refs(arg):
    return [int(m) for m in re.findall(r"#(\d+)", strip_strings(arg))]


def strip_strings(s):
    return re.sub(r"'(?:[^']|'')*'", "''", s)


def string(arg):
    a = arg.strip()
    if len(a) >= 2 and a[0] == "'" and a[-1] == "'":
        return decode(a[1:-1])[0]
    return None


def check(text):
    viol, unchecked, info = [], Counter(), {}
    rows = statements(text)
    ents, in_data, sections = {}, False, 0
    for r in rows:
        u = r.upper()
        if not in_data:
            if u == "DATA" or u.startswith("DATA("):
                in_data, sections = True, sections + 1
            continue
        if u == "ENDSEC":
            in_data = False
            continue
        m = re.match(r"#(\d+)\s*=\s*([A-Za-z0-9_]+)\s*\((.*)\)\s*$", r)
        if not m:
            viol.append("not an entity row: " + r[:60])
            continue
        ents[int(m.group(1))] = (m.group(2).upper(), split_args(m.group(3)))
    if sections == 0 or in_data:
        viol.append("no DATA section or DATA without ENDSEC")
    info["entities"] = len(ents)
    info["kinds"] = len({k for k, _ in ents.values()})

    # strings (items 1-3)
    for i, (name, args) in ents.items():
        for s in re.findall(r"'((?:[^']|'')*)'", ",".join(args)):
            for p in decode(s)[1]:
                (unchecked if "원문 대조 전" in p else Counter())[p] += 1
                if "원문 대조 전" not in p:
                    viol.append("#%d %s: %s" % (i, name, p))

    # argument counts (items 7, 8); the rest only listed
    arity_seen = defaultdict(set)
    for i, (name, args) in ents.items():
        if name in ARITY:
            want, item = ARITY[name]
            if len(args) != want:
                viol.append("#%d %s: %d arguments, values item %d says %d" % (i, name, len(args), item, want))
        else:
            arity_seen[name].add(len(args))
    for name, ns in sorted(arity_seen.items()):
        unchecked["argument count of %s %s" % (name, "/".join(map(str, sorted(ns))))] += 1

    # every reference resolves
    for i, (name, args) in ents.items():
        for r in refs(",".join(args)):
            if r not in ents:
                viol.append("#%d %s: #%d does not exist" % (i, name, r))

    # GlobalId (items 5, 6): 22 characters of the alphabet, first 0-3, no duplicates
    seen = Counter()
    for i, (name, args) in ents.items():
        if name.startswith(NOT_ROOT) or len(args) < 2:
            continue
        owner = args[1]
        owned = owner == "$" or (refs(owner) and ents.get(refs(owner)[0], ("",))[0] == "IFCOWNERHISTORY")
        g = string(args[0]) if args else None
        if not owned or g is None:
            continue
        seen[g] += 1
        if len(g) != 22 or any(c not in B64 for c in g) or g[0] not in "0123":
            viol.append("#%d %s: GlobalId %r is not 22 characters starting 0-3" % (i, name, g))
    dup = [g for g, n in seen.items() if n > 1]
    for g in dup:
        viol.append("GlobalId %s used %d times" % (g, seen[g]))
    info["global_ids"] = len(seen)

    # ports: the relations at both ends (items 8-11)
    kind = lambda r: ents.get(r, ("?",))[0]
    relating, related, nested = Counter(), Counter(), Counter()
    for i, (name, args) in ents.items():
        if name == "IFCRELCONNECTSPORTS":
            for k, tally in ((4, relating), (5, related)):
                r = refs(args[k]) if len(args) > k else []
                if len(r) != 1 or kind(r[0]) != "IFCDISTRIBUTIONPORT":
                    viol.append("#%d IFCRELCONNECTSPORTS: argument %d is not one port (item 10)" % (i, k))
                else:
                    tally[r[0]] += 1
        elif name == "IFCRELNESTS" and len(args) >= 6:
            host = refs(args[4])
            parts = refs(args[5])
            if len(host) != 1 or not parts:
                viol.append("#%d IFCRELNESTS: needs one host and its parts" % i)
            for p in parts:
                if kind(p) == "IFCDISTRIBUTIONPORT":
                    nested[p] += 1
        elif name == "IFCRELCONNECTSPORTTOELEMENT":
            viol.append("#%d IFCRELCONNECTSPORTTOELEMENT: fixed ports use IfcRelNests (item 11)" % i)
        elif name == "IFCDISTRIBUTIONPORT" and len(args) == 10:
            fd = args[7].strip(".")
            if args[7] != "$" and fd not in FLOW_DIRECTION:
                viol.append("#%d IFCDISTRIBUTIONPORT: FlowDirection %s (item 9)" % (i, args[7]))
            if args[8] != "$":
                unchecked["IfcDistributionPortTypeEnum " + args[8]] += 1
            if args[9] != "$" and args[9].strip(".") not in SYSTEM_ENUM:
                unchecked["IfcDistributionSystemEnum " + args[9]] += 1
    for p, n in list(relating.items()) + list(related.items()):
        if n > 1:
            viol.append("port #%d in %d connections on one side (item 10: 0..1)" % (p, n))
    ports = [i for i, (n, _) in ents.items() if n == "IFCDISTRIBUTIONPORT"]
    for p in ports:
        if nested[p] != 1:
            viol.append("port #%d nested %d times (item 11)" % (p, nested[p]))
    info["ports"] = len(ports)
    info["connections"] = sum(1 for n, _ in ents.values() if n == "IFCRELCONNECTSPORTS")

    # other relations: both ends present and of an entity kind
    for i, (name, args) in ents.items():
        if not name.startswith("IFCREL") or len(args) < 6:
            continue
        ends = [refs(a) for a in args[4:]]
        if not any(ends) or sum(1 for e in ends if e) < 2:
            viol.append("#%d %s: one end of the relation is empty" % (i, name))
        for e in ends:
            for r in e:
                unchecked["%s -> %s" % (name, kind(r))] += 1

    # owner history (item 12)
    for i, (name, args) in ents.items():
        if name == "IFCOWNERHISTORY" and len(args) == 8:
            if args[5] == "$" and args[3] not in ("$", ".NOTDEFINED.", ".NOCHANGE."):
                viol.append("#%d IFCOWNERHISTORY: ChangeAction %s without LastModifiedDate (item 12)" % (i, args[3]))
            elif args[3] != "$":
                unchecked["IfcChangeActionEnum " + args[3]] += 1

    # distribution systems (item 16)
    for i, (name, args) in ents.items():
        if name == "IFCDISTRIBUTIONSYSTEM" and len(args) >= 7 and args[6] != "$":
            if args[6].strip(".") not in SYSTEM_ENUM:
                unchecked["IfcDistributionSystemEnum " + args[6]] += 1

    # duct and pipe quantity names (item 13)
    for i, (name, args) in ents.items():
        if name == "IFCELEMENTQUANTITY" and len(args) >= 6:
            q = string(args[2]) or ""
            if q in ("Qto_DuctSegmentBaseQuantities", "Qto_PipeSegmentBaseQuantities"):
                for r in refs(args[5]):
                    n = string(ents.get(r, ("", ["''"]))[1][0]) or ""
                    if n not in SEGMENT_QTO:
                        viol.append("#%d %s: quantity %r is not in item 13" % (r, q, n))

    # spaces: Name is the number, aggregated into the storey (item 14)
    agg = set()
    contained = set()
    for i, (name, args) in ents.items():
        if name == "IFCRELAGGREGATES" and len(args) >= 6:
            agg.update(refs(args[5]))
        if name == "IFCRELCONTAINEDINSPATIALSTRUCTURE" and len(args) >= 6:
            contained.update(refs(args[4]))
    for i, (name, args) in ents.items():
        if name == "IFCSPACE":
            if i not in agg or i in contained:
                viol.append("#%d IFCSPACE: not aggregated into its storey (item 14)" % i)

    info["violations"] = len(viol)
    info["unchecked_kinds"] = len(unchecked)
    return viol, unchecked, info


def main(paths):
    sys.stdout.reconfigure(encoding="utf-8")
    bad = False
    report = {}
    for p in paths:
        try:
            with open(p, "rb") as f:
                raw = f.read()
            text = raw.decode("utf-8")
            viol, unchecked, info = check(text)
        except (ValueError, UnicodeDecodeError) as e:
            report[p] = {"error": str(e)}
            bad = True
            continue
        bad |= bool(viol)
        report[p] = {"info": info, "violations": viol[:50],
                     "violation_kinds": Counter(re.sub(r"#\d+", "#", v) for v in viol).most_common(40),
                     "원문 대조 전": sorted(unchecked)}
    print(json.dumps(report, ensure_ascii=False, indent=1))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
