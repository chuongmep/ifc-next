"""Write src/schema/*.txt: the rules of the IFC schemas (WHERE, UNIQUE, RULE,
the derived and inverse attributes and the functions they use, the bounds of
lists), translated from the EXPRESS files that buildingSMART publishes for IFC4 ADD2 TC1
and IFC4X3 ADD2.
Standard library only.

Run from the crate folder:

    python tools/gen_rules.py            # download the official files
    python tools/gen_rules.py FOLDER     # read them from FOLDER instead

The entities and attributes themselves are in ifcnext-write (gen_schema.py).
One item per line, written as nested lists `(head item ...)`:

    (bounds ENTITY Attr TYPE)       an attribute that is a list, or is narrowed
    (type NAME TYPE)                a defined type that is a list, has a length or is a NUMBER
    (derive ENTITY Attr KIND EXPR)  (inverse ENTITY Attr LOW HIGH FROM Attr)
    (unique ENTITY Label Attr ...)  (where OWNER Label EXPR)
    (function NAME (Param ...) ((Local KIND EXPR) ...) STATEMENT)
    (rule NAME ENTITY ((Local KIND EXPR) ...) STATEMENT Label EXPR ...)

TYPE is a name or `(set|list|array|bag LOW HIGH unique|- TYPE)` or
`(string LENGTH fixed|-)`; KIND is `-`, `set` or `(array LOW)`; HIGH is `?`
without a limit. In expressions `self` is the instance, `$x` a variable, `.X`
an enumeration value, `true`, `false`, `unknown` and `?` constants, and
everything else is `(operator operand ...)`; see src/schema/rules.rs.
"""

import re
import sys
from pathlib import Path

CRATES = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(CRATES / "ifcnext-write" / "tools"))
from gen_schema import SCHEMAS, Express, read  # noqa: E402

TOKEN = re.compile(
    r"\s*(?:(?P<real>\d+\.\d*(?:[eE][+-]?\d+)?)|(?P<int>\d+)|(?P<string>'(?:[^']|'')*')|(?P<word>[A-Za-z]\w*)"
    r"|(?P<op>:<>:|:=:|:=|<\*|<=|>=|<>|\|\||[-+*/=<>()\[\]{}|,;:.\\?]))"
)
RELATIONS = {"=", "<>", "<", ">", "<=", ">=", ":=:", ":<>:", "IN"}
BUILTINS = {"ABS", "BLENGTH", "EXISTS", "HIINDEX", "LOINDEX", "NVL", "SIZEOF", "SQRT", "TYPEOF", "USEDIN"}
CONSTANTS = {"TRUE": "true", "FALSE": "false", "UNKNOWN": "unknown", "SELF": "self"}


def text(node):
    return "(" + " ".join(map(text, node)) + ")" if isinstance(node, (list, tuple)) else str(node)


class Parser:
    """One declaration of the schema, read token by token."""

    def __init__(self, schema, source, variables=()):
        self.schema = schema
        self.variables = {v.upper(): v for v in variables}
        self.tokens = []
        at = 0
        source = source.strip()
        while at < len(source):
            m = TOKEN.match(source, at)
            if not m:
                raise SyntaxError(source[at : at + 60])
            self.tokens.append((m.lastgroup, m.group(m.lastgroup)))
            at = m.end()
        self.at = 0

    def peek(self, ahead=0):
        return self.tokens[self.at + ahead][1].upper() if self.at + ahead < len(self.tokens) else ""

    def next(self):
        self.at += 1
        return self.tokens[self.at - 1][1]

    def take(self, *what):
        if self.peek() in what:
            return self.next().upper()
        return None

    def need(self, what):
        if not self.take(what):
            raise SyntaxError(f"{what} expected, not {[t[1] for t in self.tokens[self.at : self.at + 8]]}")

    def list_of(self, item, end):
        out = []
        while not self.take(end):
            out.append(item())
            self.take(",")
        return out

    def scoped(self, name, item):
        """`item` read with the variable `name` in scope."""
        before = dict(self.variables)
        self.variables[name.upper()] = name
        out = item()
        self.variables = before
        return out

    # ------------------------------------------------------------ expressions

    def expression(self):
        left = self.sum()
        while self.peek() in RELATIONS:
            op = self.next().lower()
            left = [op, left, self.sum()]
        return left

    def sum(self):
        left = self.product()
        while op := self.take("+", "-", "OR", "XOR"):
            right = self.product()
            if op == "+" and all(isinstance(x, str) and x[0] == "'" for x in (left, right)):
                left = left[:-1] + right[1:]
            else:
                left = [op.lower(), left, right]
        return left

    def product(self):
        left = self.unary()
        while op := self.take("*", "/", "DIV", "MOD", "AND", "||"):
            left = ["merge" if op == "||" else op.lower(), left, self.unary()]
        return left

    def unary(self):
        if self.take("NOT"):
            return ["not", self.unary()]
        if self.take("-"):
            return ["neg", self.unary()]
        self.take("+")
        return self.suffixes(self.primary())

    def suffixes(self, node):
        while True:
            if self.take("."):
                node = ["attr", node, self.attribute(self.next())]
            elif self.take("\\"):
                node = ["as", node, self.next().upper()]
            elif self.take("["):
                node = ["item", node, self.expression()]
                self.need("]")
            else:
                return node

    def attribute(self, name):
        return self.schema.attributes.get(name.upper(), name)

    def primary(self):
        kind, word = self.tokens[self.at]
        self.at += 1
        if kind in ("real", "int"):
            return word
        if kind == "string":
            # 'IFC4.IFCWALL' names a type of this schema
            return "'" + word[1:-1].removeprefix(self.schema.name + ".") + "'"
        if word == "?":
            return "?"
        if word == "(":
            node = self.expression()
            self.need(")")
            return node
        if word == "[":
            return ["list", *self.list_of(self.element, "]")]
        if word == "{":
            low, op1, middle, op2, high = self.sum(), self.next(), self.sum(), self.next(), self.sum()
            self.need("}")
            return ["and", [op1, low, middle], [op2, middle, high]]
        if kind != "word":
            raise SyntaxError(f"unexpected {word} before {[t[1] for t in self.tokens[self.at : self.at + 8]]}")
        return self.name(word)

    def element(self):
        value = self.expression()
        return ["repeat", value, self.expression()] if self.take(":") else value

    def name(self, word):
        up = word.upper()
        if up in CONSTANTS:
            return CONSTANTS[up]
        if up == "QUERY":
            self.need("(")
            var = self.next()
            self.need("<*")
            source = self.expression()
            self.need("|")
            condition = self.scoped(var, self.expression)
            self.need(")")
            return ["query", var, source, condition]
        if up in self.variables:
            return "$" + self.variables[up]
        if self.peek() == "(" and (up in BUILTINS or up in self.schema.functions or up in self.schema.entities):
            self.next()
            arguments = self.list_of(self.expression, ")")
            if up in BUILTINS:
                return [up.lower(), *arguments]
            return ["new" if up in self.schema.entities else "call", up, *arguments]
        if self.peek() == "." and up in self.schema.enumerations:
            self.next()
            return "." + self.next().upper()
        if up in self.schema.attributes:
            return ["attr", "self", self.schema.attributes[up]]
        if up in self.schema.values:
            return "." + up
        raise SyntaxError(f"unknown name {word}")

    # ------------------------------------------------------------- statements

    def block(self, *ends):
        out = ["do"]
        while self.peek() not in ends:
            out.append(self.statement())
        return out

    def statement(self):
        if self.take("IF"):
            condition = self.expression()
            self.need("THEN")
            out = ["if", condition, self.block("ELSE", "END_IF")]
            if self.take("ELSE"):
                out.append(self.block("END_IF"))
            self.need("END_IF")
        elif self.take("CASE"):
            out = ["case", self.expression()]
            self.need("OF")
            while not self.take("END_CASE"):
                labels = [] if self.take("OTHERWISE") else [self.expression()]
                while self.take(","):
                    labels.append(self.expression())
                self.need(":")
                out.append([labels, self.statement()])
        elif self.take("REPEAT"):
            var = self.next()
            self.need(":=")
            first = self.expression()
            self.need("TO")
            last = self.expression()
            self.need(";")
            out = ["for", var, first, last, self.scoped(var, lambda: self.block("END_REPEAT"))]
            self.need("END_REPEAT")
        elif self.take("BEGIN"):
            out = self.block("END")
            self.need("END")
        elif self.take("RETURN"):
            self.need("(")
            out = ["return", self.expression()]
            self.need(")")
        elif self.take("ESCAPE"):
            out = "escape"
        else:
            target = self.suffixes(self.name(self.next()))
            self.need(":=")
            out = ["set", target, self.expression()]
        self.need(";")
        return out

    def locals(self):
        out = []
        if self.take("LOCAL"):
            while not self.take("END_LOCAL"):
                names = [self.next()]
                while self.take(","):
                    names.append(self.next())
                self.need(":")
                kind = self.kind()
                value = self.expression() if self.take(":=") else "?"
                self.need(";")
                for n in names:
                    self.variables[n.upper()] = n
                    out.append([n, kind, value])
            self.need(";")
        return out

    # ------------------------------------------------------------------ types

    def bounds(self):
        if not self.take("["):
            return "0", "?"
        low = self.expression()
        self.need(":")
        high = self.expression()
        self.need("]")
        return low, high

    def type(self):
        kind = self.next()
        if kind.upper() not in ("SET", "LIST", "ARRAY", "BAG"):
            if kind.upper() in ("STRING", "BINARY") and self.take("("):
                length = self.next()
                self.need(")")
                return ["string", length, "fixed" if self.take("FIXED") else "-"]
            if self.take(":"):  # GENERIC : label
                self.next()
            return kind.upper()
        low, high = self.bounds()
        self.need("OF")
        unique = "unique" if self.take("UNIQUE") else "-"
        self.take("OPTIONAL")
        return [kind.lower(), low, high, unique, self.type()]

    def kind(self):
        """What a value of this type is made to be when it is assigned."""
        ty = self.type()
        if ty[0] == "array":
            return ["array", ty[1]]
        return "set" if ty[0] == "set" else "-"


class Rules(Express):
    """The rules of one EXPRESS schema, as lines."""

    def __init__(self, source):
        super().__init__(source)
        source = re.sub(r"\(\*.*?\*\)", " ", source, flags=re.S)
        source = re.sub(r"--[^\n]*", " ", source)
        self.name = re.search(r"\bSCHEMA\s+(\w+)", source).group(1).upper()
        self.bodies = {k: re.findall(rf"^\s*{k}\s+(\w+)(.*?)END_{k}\s*;", source, re.S | re.M) for k in ("TYPE", "ENTITY", "FUNCTION", "RULE")}
        self.functions = {name.upper() for name, _ in self.bodies["FUNCTION"]}
        self.enumerations = {n for n, b in self.types.items() if b.upper().startswith("ENUMERATION")}
        self.values = {v for n in self.enumerations for v in re.findall(r"\w+", self.types[n].upper().split("(", 1)[1])}
        # attribute names, upper case to the way the schema writes them
        self.attributes = {}
        for e in self.entities.values():
            for n in [a[0] for a in e["explicit"]] + e["derived"] + e["inverse"]:
                self.attributes[n.upper()] = n
        for _, body in self.bodies["ENTITY"]:
            for n in re.findall(r"^\s*(\w+)\s*:[^;]*?:=", self.sections(body).get("DERIVE", ""), re.M):
                self.attributes[n.upper()] = n

    @staticmethod
    def sections(body):
        _, rest = body.split(";", 1)
        parts = re.split(r"^\s*(DERIVE|INVERSE|UNIQUE|WHERE)\b", rest, flags=re.M)
        return {"EXPLICIT": parts[0]} | dict(zip(parts[1::2], parts[2::2]))

    def where(self, owner, section):
        p = Parser(self, section)
        while p.peek():
            label = p.next()
            p.need(":")
            yield ["where", owner, label, p.expression()]
            p.need(";")

    def lines(self):
        for name, body in sorted(self.bodies["TYPE"]):
            base, *rest = re.split(r"^\s*WHERE\b", body.strip().removeprefix("="), flags=re.M)
            if not re.match(r"\s*(ENUMERATION|SELECT)\b", base, re.I):
                ty = Parser(self, base).type()
                if isinstance(ty, list) or ty == "NUMBER":
                    yield ["type", name.upper(), ty]
            for section in rest:
                yield from self.where(name.upper(), section)
        for name, body in sorted(self.bodies["ENTITY"]):
            yield from self.entity_lines(name.upper(), self.sections(body))
        for name, body in sorted(self.bodies["FUNCTION"]):
            yield self.function(name.upper(), body)
        for name, body in sorted(self.bodies["RULE"]):
            yield self.rule(name, body)

    def entity_lines(self, entity, sections):
        p = Parser(self, sections["EXPLICIT"])
        while p.peek():
            narrowed = p.take("SELF")
            if narrowed:
                p.need("\\")
                p.next()
                p.need(".")
            names = [p.next()]
            while p.take(","):
                names.append(p.next())
            p.need(":")
            p.take("OPTIONAL")
            ty = p.type()
            p.need(";")
            if narrowed or isinstance(ty, list):
                yield from (["bounds", entity, n, ty] for n in names)
        p = Parser(self, sections.get("DERIVE", ""))
        while p.peek():
            if p.take("SELF"):
                p.need("\\")
                p.next()
                p.need(".")
            name = p.next()
            p.need(":")
            kind = p.kind()
            p.need(":=")
            yield ["derive", entity, name, kind, p.expression()]
            p.need(";")
        p = Parser(self, sections.get("INVERSE", ""))
        while p.peek():
            name = p.next()
            p.need(":")
            low, high = "1", "1"
            if p.take("SET", "BAG"):
                low, high = p.bounds()
                p.need("OF")
            source = p.next().upper()
            p.need("FOR")
            yield ["inverse", entity, name, low, high, source, p.attribute(p.next())]
            p.need(";")
        p = Parser(self, sections.get("UNIQUE", ""))
        while p.peek():
            label = p.next()
            p.need(":")
            names = []
            while not p.take(";"):
                if p.take("SELF"):
                    p.need("\\")
                    p.next()
                    p.need(".")
                names.append(p.attribute(p.next()))
                p.take(",")
            yield ["unique", entity, label, *names]
        yield from self.where(entity, sections.get("WHERE", ""))

    def function(self, name, body):
        p = Parser(self, body)
        parameters = []
        p.need("(")
        while not p.take(")"):
            names = [p.next()]
            while p.take(","):
                names.append(p.next())
            p.need(":")
            p.type()
            p.take(";")
            parameters += names
        p.variables = {n.upper(): n for n in parameters}
        p.need(":")
        p.type()
        p.need(";")
        return ["function", name, parameters, p.locals(), p.block("")]

    def rule(self, name, body):
        p = Parser(self, body)
        p.need("FOR")
        p.need("(")
        entity = p.next()
        p.need(")")
        p.need(";")
        p.variables = {entity.upper(): entity}
        out = ["rule", name, entity, p.locals(), p.block("WHERE")]
        p.need("WHERE")
        while p.peek():
            out.append(p.next())
            p.need(":")
            out.append(p.expression())
            p.need(";")
        return out


# Names the EXPRESS files misspell. As written, the rules would refuse every
# clipped IfcSweptDiskSolid, and every IfcTransformer with an IfcTransformerType.
MISPRINTS = {"IFCSWEPTDISCSOLID": "IFCSWEPTDISKSOLID", "IFCTRANFORMERTYPE": "IFCTRANSFORMERTYPE"}


def main():
    folder = sys.argv[1] if len(sys.argv) > 1 else None
    out = Path(__file__).resolve().parent.parent / "src" / "schema"
    for name, path, sha256 in SCHEMAS:
        if name == "ifc2x3":
            continue  # its EXPRESS file reserves all rights
        source = read(path, sha256, folder)
        for wrong, right in MISPRINTS.items():
            source = source.replace(wrong, right)
        lines = [text(line) for line in Rules(source).lines()]
        note = f"; translated from {path.rsplit('/', 1)[1]}, copyright buildingSMART International Limited, by tools/gen_rules.py"
        (out / f"{name}.txt").write_text("\n".join([note, *lines]) + "\n", encoding="utf-8", newline="\n")
        print(name, *(f"{sum(l.startswith('(' + k + ' ') for l in lines)} {k}" for k in ("where", "unique", "derive", "inverse", "function", "rule")))


if __name__ == "__main__":
    main()
