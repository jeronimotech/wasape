#!/usr/bin/env python3
"""Extract protobuf schemas from the public WhatsApp Web bundle and generate
prost-based Rust types.

What it does, and nothing more:
  1. Fetches the bundle into a temporary directory (bundle.py). Nothing is
     executed; scripts are read as text.
  2. Reads the schema descriptors of every `*.pb` module (message names, field
     names, numbers, types, labels, enums, oneofs, maps) into a neutral JSON IR:
     crates/wasape-proto/data/wa-protos.json.
  3. Generates Rust types from that IR into crates/wasape-proto/src/pb/.
  4. Deletes the downloads. No Meta JavaScript is stored in the repo.

Documented process allowed by docs/research/DECISIONES.md (D9). Stdlib only.

Usage:
  python3 -I tools/wa-web/protos.py            # fetch, write IR and Rust
  python3 -I tools/wa-web/protos.py --check    # exit 1 if schemas changed
  python3 -I tools/wa-web/protos.py --render   # regenerate Rust from the IR
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from bundle import BASE_URL, Bundle, fetch_modules  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
IR_OUT = ROOT / "crates/wasape-proto/data/wa-protos.json"
RUST_DIR = ROOT / "crates/wasape-proto/src/pb"

# ----------------------------------------------------------------- parsing

ALIAS_RE = re.compile(r'\(([\w$]+)=o\("([A-Za-z0-9_.$]+)"\)\)')
ENUM_RE = re.compile(
    r'(?<![\w$.])([\w$]+)=(?:\([\w$]+=n\("\$InternalEnum"\)\)|n\("\$InternalEnum"\)|[\w$]+)\((\{[^{}]*\})\)'
)
ENUM_BODY_RE = re.compile(r"\{(?:[A-Za-z_$][\w$]*:-?\d+,?)*\}")
MESSAGE_RE = re.compile(r'(?<![\w$.])([\w$]+)\.name="([^"]+)",\1\.internalSpec=')
DEFAULTS_RE = r"(?<![\w$.]){var}\.internalDefaults="
EXPORT_RE = re.compile(r"(?<![\w$.])l\.([A-Za-z0-9_$]+)=([\w$]+)")
TYPE_RE = re.compile(r"TYPES\.(\w+)")
FLAG_RE = re.compile(r"FLAGS\.(\w+)")


def balanced(text: str, start: int) -> str:
    """Returns the bracketed expression starting at text[start] ('{' or '[')."""
    pairs = {"{": "}", "[": "]", "(": ")"}
    stack = []
    i = start
    in_str = None
    while i < len(text):
        c = text[i]
        if in_str:
            if c == "\\":
                i += 1
            elif c == in_str:
                in_str = None
        elif c in "\"'":
            in_str = c
        elif c in pairs:
            stack.append(pairs[c])
        elif stack and c == stack[-1]:
            stack.pop()
            if not stack:
                return text[start : i + 1]
        i += 1
    raise ValueError(f"unbalanced expression at {start}")


def split_top(body: str) -> list[str]:
    """Splits the inside of a {...} or [...] on top-level commas."""
    inner = body[1:-1]
    parts, depth, cur, in_str = [], 0, [], None
    i = 0
    while i < len(inner):
        c = inner[i]
        if in_str:
            cur.append(c)
            if c == "\\" and i + 1 < len(inner):
                cur.append(inner[i + 1])
                i += 1
            elif c == in_str:
                in_str = None
        elif c in "\"'":
            in_str = c
            cur.append(c)
        elif c in "{[(":
            depth += 1
            cur.append(c)
        elif c in "}])":
            depth -= 1
            cur.append(c)
        elif c == "," and depth == 0:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(c)
        i += 1
    if "".join(cur).strip():
        parts.append("".join(cur))
    return [p.strip() for p in parts]


def short_name(module: str) -> str:
    base = module[: -len(".pb")]
    for prefix in ("WAWebProtobufs", "WAWebProtobuf"):
        if base.startswith(prefix) and len(base) > len(prefix):
            return base[len(prefix) :]
    return base


def parse_module(module: str, text: str) -> dict:
    aliases = {a: m for a, m in ALIAS_RE.findall(text)}
    exports = EXPORT_RE.findall(text)
    export_by_var: dict[str, list[str]] = {}
    for name, var in exports:
        export_by_var.setdefault(var, []).append(name)

    enums: dict[str, dict] = {}  # var -> {name, values}
    for var, body in ENUM_RE.findall(text):
        if not ENUM_BODY_RE.fullmatch(body):
            continue  # not a protobuf enum (e.g. a string-valued constant map)
        values = {k: int(v) for k, v in re.findall(r"([\w$]+):(-?\d+)", body)}
        names = [n for n in export_by_var.get(var, []) if not n.endswith("Spec")]
        enums[var] = {"name": names[0] if names else None, "values": values}

    messages: dict[str, dict] = {}  # var -> message
    for m in MESSAGE_RE.finditer(text):
        var, name = m.group(1), m.group(2)
        spec = balanced(text, m.end())
        defaults = {}
        dm = re.search(DEFAULTS_RE.format(var=re.escape(var)), text)
        if dm:
            dbody = balanced(text, dm.end())
            for part in split_top(dbody):
                k, _, v = part.partition(":")
                try:
                    defaults[k.strip('"')] = json.loads(v.replace("!0", "true").replace("!1", "false"))
                except json.JSONDecodeError:
                    defaults[k.strip('"')] = v
        messages[var] = {"name": name, "spec": spec, "defaults": defaults}

    def resolve(ref: str) -> dict:
        ref = ref.strip()
        ext = re.fullmatch(r'(?:\([\w$]+=)?o\("([A-Za-z0-9_.$]+)"\)\)?\.([\w$]+)', ref)
        if ext:
            return external(ext.group(1), ext.group(2))
        al = re.fullmatch(r"([\w$]+)\.([\w$]+)", ref)
        if al and al.group(1) in aliases:
            return external(aliases[al.group(1)], al.group(2))
        if ref in messages:
            return {"kind": "message", "module": short_name(module), "name": messages[ref]["name"]}
        if ref in enums:
            return {"kind": "enum", "module": short_name(module), "var": ref}
        raise ValueError(f"{module}: cannot resolve reference {ref!r}")

    def external(mod: str, attr: str) -> dict:
        if attr.endswith("Spec"):
            return {"kind": "message", "module": short_name(mod), "name": attr[: -len("Spec")]}
        return {"kind": "enum", "module": short_name(mod), "name": attr}

    out_messages = []
    for var, msg in messages.items():
        fields, oneofs = [], {}
        for part in split_top(msg["spec"]):
            key, _, val = part.partition(":")
            key = key.strip().strip('"')
            if key == "__oneofs__":
                for g in split_top(val.strip()):
                    gname, _, glist = g.partition(":")
                    oneofs[gname.strip().strip('"')] = json.loads(glist)
                continue
            if key.startswith("__"):
                continue
            items = split_top(val.strip())
            num = int(items[0])
            typ = TYPE_RE.findall(items[1])
            flags = FLAG_RE.findall(items[1])
            field = {"name": key, "number": num, "type": typ[-1], "flags": flags}
            if field["type"] in ("MESSAGE", "ENUM"):
                field["ref"] = resolve(items[2])
            elif field["type"] == "MAP":
                kv = split_top(items[2])
                field["key"] = TYPE_RE.findall(kv[0])[-1]
                vt = TYPE_RE.findall(kv[1])
                if vt:
                    field["value"] = vt[-1]
                else:
                    field["value_ref"] = resolve(kv[1])
            fields.append(field)
        out_messages.append({"name": msg["name"], "fields": fields, "oneofs": oneofs, "defaults": msg["defaults"]})

    # Name enums that were not exported after the field that uses them.
    for msg in out_messages:
        for f in msg["fields"]:
            for ref in (f.get("ref"), f.get("value_ref")):
                if ref and ref["kind"] == "enum" and "var" in ref:
                    e = enums[ref["var"]]
                    if e["name"] is None:
                        e["name"] = msg["name"] + "$" + f["name"][:1].upper() + f["name"][1:]
    for msg in out_messages:
        for f in msg["fields"]:
            for ref in (f.get("ref"), f.get("value_ref")):
                if ref and "var" in ref:
                    ref["name"] = enums[ref.pop("var")]["name"]

    out_enums = [{"name": e["name"], "values": e["values"]} for e in enums.values() if e["name"]]
    out_messages.sort(key=lambda m: m["name"])
    out_enums.sort(key=lambda e: e["name"])
    return {"source_module": module, "messages": out_messages, "enums": out_enums}


def extract(expected: list[str]) -> dict:
    # For development only: WA_WEB_MODULE_DIR points at a directory of module
    # texts (one file per module name) outside the repo, to avoid re-fetching.
    local = os.environ.get("WA_WEB_MODULE_DIR")
    if local:
        files = sorted(pathlib.Path(local).glob("*.pb"))
        bundle = Bundle(None, {f.name: f.read_text("utf-8") for f in files})
    else:
        bundle = fetch_modules(lambda name: name.endswith(".pb"), expected)
    if not bundle.modules:
        sys.exit("no .pb modules found; the bundle layout changed")
    modules = {}
    for name in sorted(bundle.modules):
        modules[short_name(name)] = parse_module(name, bundle.modules[name])
    return {
        "modules": modules,
        "provenance": {
            "source": BASE_URL,
            "client_revision": bundle.client_revision,
            "extracted_at": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "tool": "tools/wa-web/protos.py",
        },
    }


# ----------------------------------------------------------------- codegen

RUST_KEYWORDS = {
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for",
    "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where",
    "while", "async", "await", "dyn", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield", "try", "gen",
}
SCALARS = {
    "INT32": ("int32", "i32"), "INT64": ("int64", "i64"), "UINT32": ("uint32", "u32"),
    "UINT64": ("uint64", "u64"), "SINT32": ("sint32", "i32"), "SINT64": ("sint64", "i64"),
    "BOOL": ("bool", "bool"), "FIXED64": ("fixed64", "u64"), "SFIXED64": ("sfixed64", "i64"),
    "DOUBLE": ("double", "f64"), "STRING": ("string", "::prost::alloc::string::String"),
    "BYTES": ("bytes", "::prost::alloc::vec::Vec<u8>"), "FIXED32": ("fixed32", "u32"),
    "SFIXED32": ("sfixed32", "i32"), "FLOAT": ("float", "f32"),
}
NUMERIC = {k for k in SCALARS if k not in ("STRING", "BYTES")}


def snake(name: str) -> str:
    s = re.sub(r"([a-z])([A-Z])", r"\1_\2", name)
    s = re.sub(r"([0-9])([A-Z][a-z])", r"\1_\2", s)
    s = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", s)
    s = re.sub(r"[^A-Za-z0-9_]", "_", s).lower()
    if s[:1].isdigit():
        s = "_" + s
    return s


def ident(name: str) -> str:
    s = snake(name)
    if s in ("self", "super", "crate"):
        return s + "_"
    return f"r#{s}" if s in RUST_KEYWORDS else s


def camel(name: str) -> str:
    out = "".join(p[:1].upper() + p[1:].lower() for p in re.split(r"[_$]+", name) if p)
    if not out or out[:1].isdigit():
        out = "V" + out
    return out + "_" if out == "Self" else out


def type_path(module: str, full: str) -> str:
    parts = full.split("$")
    mods = "::".join(snake(p) for p in parts[:-1])
    inner = f"{mods}::" if mods else ""
    return f"crate::pb::{snake(module)}::{inner}{parts[-1]}"


def boxed_edges(ir: dict) -> set[tuple[str, str]]:
    """Singular message edges that are part of a cycle need Box."""
    graph: dict[str, set[str]] = {}
    for mod, m in ir["modules"].items():
        for msg in m["messages"]:
            key = f"{mod}.{msg['name']}"
            graph.setdefault(key, set())
            for f in msg["fields"]:
                if f["type"] == "MESSAGE" and "REPEATED" not in f["flags"]:
                    graph[key].add(f"{f['ref']['module']}.{f['ref']['name']}")
    # Tarjan's SCC.
    index, low, stack, on, comp = {}, {}, [], set(), {}
    counter = [0]
    sys.setrecursionlimit(100000)

    def visit(v: str) -> None:
        index[v] = low[v] = counter[0]
        counter[0] += 1
        stack.append(v)
        on.add(v)
        for w in graph.get(v, ()):
            if w not in index:
                visit(w)
                low[v] = min(low[v], low[w])
            elif w in on:
                low[v] = min(low[v], index[w])
        if low[v] == index[v]:
            while True:
                w = stack.pop()
                on.discard(w)
                comp[w] = v
                if w == v:
                    break

    for v in list(graph):
        if v not in index:
            visit(v)
    return {(v, w) for v, ws in graph.items() for w in ws if comp.get(v) == comp.get(w)}


class Tree:
    def __init__(self) -> None:
        self.items: list[str] = []
        self.children: dict[str, Tree] = {}

    def child(self, path: list[str]) -> "Tree":
        t = self
        for p in path:
            t = t.children.setdefault(p, Tree())
        return t

    def render(self, indent: int = 0) -> list[str]:
        pad = "    " * indent
        out = []
        for item in self.items:
            out += [pad + line if line else "" for line in item.splitlines()]
            out.append("")
        for name in sorted(self.children):
            out.append(f"{pad}pub mod {snake(name)} {{")
            out += self.children[name].render(indent + 1)
            out.append(f"{pad}}}")
            out.append("")
        return out


def render_field(mod: str, msg: dict, f: dict, boxed: set) -> str:
    name = ident(f["name"])
    tag = f'tag = "{f["number"]}"'
    flags = f["flags"]
    repeated = "REPEATED" in flags
    required = "REQUIRED" in flags
    label = "repeated" if repeated else ("required" if required else "optional")
    t = f["type"]
    if t == "MAP":
        k_proto, k_rust = SCALARS[f["key"]]
        if "value" in f:
            v_proto, v_rust = SCALARS[f["value"]]
        elif f["value_ref"]["kind"] == "message":
            v_proto, v_rust = "message", type_path(f["value_ref"]["module"], f["value_ref"]["name"])
        else:
            v_proto = f'enumeration({type_path(f["value_ref"]["module"], f["value_ref"]["name"])})'
            v_rust = "i32"
        return (f'#[prost(map = "{k_proto}, {v_proto}", {tag})]\n'
                f"pub {name}: ::std::collections::HashMap<{k_rust}, {v_rust}>,")
    if t == "MESSAGE":
        path = type_path(f["ref"]["module"], f["ref"]["name"])
        is_boxed = (f"{mod}.{msg['name']}", f"{f['ref']['module']}.{f['ref']['name']}") in boxed and not repeated
        inner = f"::prost::alloc::boxed::Box<{path}>" if is_boxed else path
        box_attr = ", boxed" if is_boxed else ""
        rust = f"::prost::alloc::vec::Vec<{path}>" if repeated else (inner if required else f"::core::option::Option<{inner}>")
        return f"#[prost(message, {label}{box_attr}, {tag})]\npub {name}: {rust},"
    if t == "ENUM":
        path = type_path(f["ref"]["module"], f["ref"]["name"])
        packed = ', packed = "true"' if "PACKED" in flags else (', packed = "false"' if repeated else "")
        rust = "::prost::alloc::vec::Vec<i32>" if repeated else ("i32" if required else "::core::option::Option<i32>")
        return f'#[prost(enumeration = "{path}", {label}{packed}, {tag})]\npub {name}: {rust},'
    proto, rust = SCALARS[t]
    extra = ""
    if repeated and t in NUMERIC:
        extra = ', packed = "true"' if "PACKED" in flags else ', packed = "false"'
    if t == "BYTES":
        proto = 'bytes = "vec"'
    rust = f"::prost::alloc::vec::Vec<{rust}>" if repeated else (rust if required else f"::core::option::Option<{rust}>")
    return f"#[prost({proto}, {label}{extra}, {tag})]\npub {name}: {rust},"


def render_message(mod: str, msg: dict, boxed: set) -> str:
    short = msg["name"].split("$")[-1]
    lines = [f"/// `{msg['name']}`"]
    if msg["oneofs"]:
        groups = "; ".join(f"{g}: {', '.join(fs)}" for g, fs in msg["oneofs"].items())
        lines.append(f"///\n/// Oneof groups (set at most one field of each): {groups}.")
    lines.append("#[derive(Clone, PartialEq, ::prost::Message)]")
    lines.append(f"pub struct {short} {{")
    for f in sorted(msg["fields"], key=lambda f: f["number"]):
        lines += ["    " + line for line in render_field(mod, msg, f, boxed).splitlines()]
    lines.append("}")
    return "\n".join(lines)


def render_enum(e: dict) -> str:
    short = e["name"].split("$")[-1]
    seen_names, seen_values, variants = set(), set(), []
    for k, v in e["values"].items():
        if v in seen_values:
            continue
        n = camel(k)
        while n in seen_names:
            n += f"V{v}"
        seen_names.add(n)
        seen_values.add(v)
        variants.append(f"    /// `{k}`\n    {n} = {v},")
    if not variants:
        variants.append("    Unspecified = 0,")
    head = (f"/// `{e['name']}`\n"
            "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, ::prost::Enumeration)]\n"
            f"#[repr(i32)]\npub enum {short} {{")
    return head + "\n" + "\n".join(variants) + "\n}"


def render_rust(ir: dict) -> dict[str, str]:
    boxed = boxed_edges(ir)
    p = ir["provenance"]
    files = {}
    for mod, m in sorted(ir["modules"].items()):
        tree = Tree()
        for e in m["enums"]:
            tree.child(e["name"].split("$")[:-1]).items.append(render_enum(e))
        for msg in m["messages"]:
            tree.child(msg["name"].split("$")[:-1]).items.append(render_message(mod, msg, boxed))
        header = [
            "// @generated by tools/wa-web/protos.py from data/wa-protos.json. Do not edit.",
            f"// Source: {p['source']} (module {m['source_module']}), client revision {p['client_revision']}.",
            "",
        ]
        files[f"{snake(mod)}.rs"] = "\n".join(header + tree.render()).rstrip() + "\n"
    mods = sorted(snake(m) for m in ir["modules"])
    files["mod.rs"] = "\n".join(
        ["// @generated by tools/wa-web/protos.py. Do not edit.", ""] + [f"pub mod {m};" for m in mods]
    ) + "\n"
    return files


def write_rust(ir: dict) -> None:
    RUST_DIR.mkdir(parents=True, exist_ok=True)
    for old in RUST_DIR.glob("*.rs"):
        old.unlink()
    for name, text in render_rust(ir).items():
        (RUST_DIR / name).write_text(text, "utf-8")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true", help="compare with the stored IR and exit 1 on change")
    ap.add_argument("--render", action="store_true", help="only regenerate Rust from the stored IR")
    ap.add_argument("--allow-missing", action="store_true", help="accept that WhatsApp Web removed modules we have")
    args = ap.parse_args()

    if args.render:
        write_rust(json.loads(IR_OUT.read_text("utf-8")))
        return

    stored = json.loads(IR_OUT.read_text("utf-8")) if IR_OUT.exists() else {}
    known = stored.get("modules", {})
    ir = extract([] if args.allow_missing else [m["source_module"] for m in known.values()])
    if args.check:
        same = known == ir["modules"]
        differ = sorted(n for n in known.keys() | ir["modules"].keys() if known.get(n) != ir["modules"].get(n))
        print(json.dumps({"changed": not same, "modules": differ, **ir["provenance"]}))
        sys.exit(0 if same else 1)

    IR_OUT.parent.mkdir(parents=True, exist_ok=True)
    IR_OUT.write_text(json.dumps(ir, ensure_ascii=False, indent=1) + "\n", "utf-8")
    write_rust(ir)
    n_msg = sum(len(m["messages"]) for m in ir["modules"].values())
    n_enum = sum(len(m["enums"]) for m in ir["modules"].values())
    print(f"wrote {IR_OUT.relative_to(ROOT)} and {RUST_DIR.relative_to(ROOT)}/: "
          f"{len(ir['modules'])} modules, {n_msg} messages, {n_enum} enums, "
          f"revision {ir['provenance']['client_revision']}")


if __name__ == "__main__":
    main()
