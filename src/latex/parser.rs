//! Hand-written recursive-descent parser for the supported LaTeX subset.
//!
//! The parser treats source text strictly as data: it never expands macros,
//! never reads files, and rejects unknown commands rather than skipping them.

use super::ast::{
    AccentKind, AtomClass, Block, ColumnAlign, DisplayLayout, Document, DocumentConfig, FracMode,
    Inline, ListItem, ListKind, MathAlphabet, MathBlock, MathNode, MatrixKind, StackKind,
    StyleLevel, TableBlock, TableRow, TableRule, TextStyle, TitlePageItem,
};
use super::bidi;
use super::fonts::Fonts;
use super::{
    LatexError, LatexErrorCode, MAX_MATH_NODES, MAX_MATRIX_COLUMNS, MAX_MATRIX_ROWS,
    MAX_NESTING_DEPTH,
};

const SUPPORTED_PACKAGES: &[&str] = &[
    "inputenc",
    "fontenc",
    "amsmath",
    "amssymb",
    "amsfonts",
    "graphicx",
    "geometry",
    "xcolor",
    "booktabs",
    "hyperref",
    "lmodern",
    "setspace",
    "array",
    "longtable",
    "float",
    "listings",
    "caption",
    "enumitem",
    "fancyhdr",
];
const MAX_TABLE_ROWS: usize = 500;
const MAX_TABLE_COLUMNS: usize = 16;

pub(crate) fn parse(source: &str, fonts: &Fonts) -> Result<Document, LatexError> {
    let mut parser = Parser::new(source, fonts);
    parser.parse_document()
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SymbolEntry {
    pub name: &'static str,
    pub ch: char,
    pub class: AtomClass,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GreekEntry {
    pub name: &'static str,
    pub ch: char,
    pub italic: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct BigOpEntry {
    pub name: &'static str,
    pub ch: char,
    pub integral: bool,
    pub limits: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct NamedOpEntry {
    pub name: &'static str,
    pub limits: bool,
}

const fn sym(name: &'static str, ch: char, class: AtomClass) -> SymbolEntry {
    SymbolEntry { name, ch, class }
}

const fn greek(name: &'static str, ch: char, italic: bool) -> GreekEntry {
    GreekEntry { name, ch, italic }
}

pub(crate) const GREEK: &[GreekEntry] = &[
    greek("alpha", '\u{03B1}', true),
    greek("beta", '\u{03B2}', true),
    greek("gamma", '\u{03B3}', true),
    greek("delta", '\u{03B4}', true),
    greek("epsilon", '\u{03B5}', true),
    greek("zeta", '\u{03B6}', true),
    greek("eta", '\u{03B7}', true),
    greek("theta", '\u{03B8}', true),
    greek("iota", '\u{03B9}', true),
    greek("kappa", '\u{03BA}', true),
    greek("lambda", '\u{03BB}', true),
    greek("mu", '\u{03BC}', true),
    greek("nu", '\u{03BD}', true),
    greek("xi", '\u{03BE}', true),
    greek("omicron", '\u{03BF}', true),
    greek("pi", '\u{03C0}', true),
    greek("rho", '\u{03C1}', true),
    greek("sigma", '\u{03C3}', true),
    greek("tau", '\u{03C4}', true),
    greek("upsilon", '\u{03C5}', true),
    greek("phi", '\u{03C6}', true),
    greek("chi", '\u{03C7}', true),
    greek("psi", '\u{03C8}', true),
    greek("omega", '\u{03C9}', true),
    greek("varepsilon", '\u{03F5}', false),
    greek("vartheta", '\u{03D1}', false),
    greek("varpi", '\u{03D6}', false),
    greek("varrho", '\u{03F1}', false),
    greek("varsigma", '\u{03C2}', false),
    greek("varkappa", '\u{03F0}', false),
    greek("varphi", '\u{03D5}', false),
    greek("Gamma", '\u{0393}', false),
    greek("Delta", '\u{0394}', false),
    greek("Theta", '\u{0398}', false),
    greek("Lambda", '\u{039B}', false),
    greek("Xi", '\u{039E}', false),
    greek("Pi", '\u{03A0}', false),
    greek("Sigma", '\u{03A3}', false),
    greek("Upsilon", '\u{03A5}', false),
    greek("Phi", '\u{03A6}', false),
    greek("Psi", '\u{03A8}', false),
    greek("Omega", '\u{03A9}', false),
];

pub(crate) const BIG_OPS: &[BigOpEntry] = &[
    BigOpEntry {
        name: "sum",
        ch: '\u{2211}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "prod",
        ch: '\u{220F}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "coprod",
        ch: '\u{2210}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "int",
        ch: '\u{222B}',
        integral: true,
        limits: true,
    },
    BigOpEntry {
        name: "iint",
        ch: '\u{222C}',
        integral: true,
        limits: true,
    },
    BigOpEntry {
        name: "iiint",
        ch: '\u{222D}',
        integral: true,
        limits: true,
    },
    BigOpEntry {
        name: "oint",
        ch: '\u{222E}',
        integral: true,
        limits: true,
    },
    BigOpEntry {
        name: "bigcup",
        ch: '\u{22C3}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "bigcap",
        ch: '\u{22C2}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "bigsqcup",
        ch: '\u{2A06}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "bigvee",
        ch: '\u{22C1}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "bigwedge",
        ch: '\u{22C0}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "bigoplus",
        ch: '\u{2A01}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "bigotimes",
        ch: '\u{2A02}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "bigodot",
        ch: '\u{2A00}',
        integral: false,
        limits: true,
    },
    BigOpEntry {
        name: "biguplus",
        ch: '\u{2A04}',
        integral: false,
        limits: true,
    },
];

pub(crate) const NAMED_OPS: &[NamedOpEntry] = &[
    NamedOpEntry {
        name: "arcsin",
        limits: false,
    },
    NamedOpEntry {
        name: "arccos",
        limits: false,
    },
    NamedOpEntry {
        name: "arctan",
        limits: false,
    },
    NamedOpEntry {
        name: "arg",
        limits: false,
    },
    NamedOpEntry {
        name: "cos",
        limits: false,
    },
    NamedOpEntry {
        name: "cosh",
        limits: false,
    },
    NamedOpEntry {
        name: "cot",
        limits: false,
    },
    NamedOpEntry {
        name: "coth",
        limits: false,
    },
    NamedOpEntry {
        name: "csc",
        limits: false,
    },
    NamedOpEntry {
        name: "deg",
        limits: false,
    },
    NamedOpEntry {
        name: "dim",
        limits: false,
    },
    NamedOpEntry {
        name: "exp",
        limits: false,
    },
    NamedOpEntry {
        name: "hom",
        limits: false,
    },
    NamedOpEntry {
        name: "ker",
        limits: false,
    },
    NamedOpEntry {
        name: "lg",
        limits: false,
    },
    NamedOpEntry {
        name: "ln",
        limits: false,
    },
    NamedOpEntry {
        name: "log",
        limits: false,
    },
    NamedOpEntry {
        name: "sec",
        limits: false,
    },
    NamedOpEntry {
        name: "sin",
        limits: false,
    },
    NamedOpEntry {
        name: "sinh",
        limits: false,
    },
    NamedOpEntry {
        name: "tan",
        limits: false,
    },
    NamedOpEntry {
        name: "tanh",
        limits: false,
    },
    NamedOpEntry {
        name: "det",
        limits: true,
    },
    NamedOpEntry {
        name: "gcd",
        limits: true,
    },
    NamedOpEntry {
        name: "inf",
        limits: true,
    },
    NamedOpEntry {
        name: "lim",
        limits: true,
    },
    NamedOpEntry {
        name: "liminf",
        limits: true,
    },
    NamedOpEntry {
        name: "limsup",
        limits: true,
    },
    NamedOpEntry {
        name: "max",
        limits: true,
    },
    NamedOpEntry {
        name: "min",
        limits: true,
    },
    NamedOpEntry {
        name: "Pr",
        limits: true,
    },
    NamedOpEntry {
        name: "sup",
        limits: true,
    },
];

pub(crate) const SYMBOLS: &[SymbolEntry] = &[
    // Binary operators.
    sym("pm", '\u{00B1}', AtomClass::Bin),
    sym("mp", '\u{2213}', AtomClass::Bin),
    sym("times", '\u{00D7}', AtomClass::Bin),
    sym("div", '\u{00F7}', AtomClass::Bin),
    sym("cdot", '\u{22C5}', AtomClass::Bin),
    sym("ast", '\u{2217}', AtomClass::Bin),
    sym("star", '\u{22C6}', AtomClass::Bin),
    sym("circ", '\u{2218}', AtomClass::Bin),
    sym("bullet", '\u{2219}', AtomClass::Bin),
    sym("cap", '\u{2229}', AtomClass::Bin),
    sym("cup", '\u{222A}', AtomClass::Bin),
    sym("sqcap", '\u{2293}', AtomClass::Bin),
    sym("sqcup", '\u{2294}', AtomClass::Bin),
    sym("vee", '\u{2228}', AtomClass::Bin),
    sym("wedge", '\u{2227}', AtomClass::Bin),
    sym("setminus", '\u{2216}', AtomClass::Bin),
    sym("smallsetminus", '\u{2216}', AtomClass::Bin),
    sym("oplus", '\u{2295}', AtomClass::Bin),
    sym("ominus", '\u{2296}', AtomClass::Bin),
    sym("otimes", '\u{2297}', AtomClass::Bin),
    sym("oslash", '\u{2298}', AtomClass::Bin),
    sym("odot", '\u{2299}', AtomClass::Bin),
    sym("uplus", '\u{228E}', AtomClass::Bin),
    sym("diamond", '\u{22C4}', AtomClass::Bin),
    sym("triangleleft", '\u{25C1}', AtomClass::Bin),
    sym("triangleright", '\u{25B7}', AtomClass::Bin),
    sym("bigtriangleup", '\u{25B3}', AtomClass::Bin),
    sym("bigtriangledown", '\u{25BD}', AtomClass::Bin),
    sym("wr", '\u{2240}', AtomClass::Bin),
    sym("amalg", '\u{2A3F}', AtomClass::Bin),
    sym("dagger", '\u{2020}', AtomClass::Bin),
    sym("ddagger", '\u{2021}', AtomClass::Bin),
    sym("ltimes", '\u{22C9}', AtomClass::Bin),
    sym("rtimes", '\u{22CA}', AtomClass::Bin),
    // Relations and arrows.
    sym("le", '\u{2264}', AtomClass::Rel),
    sym("leq", '\u{2264}', AtomClass::Rel),
    sym("ge", '\u{2265}', AtomClass::Rel),
    sym("geq", '\u{2265}', AtomClass::Rel),
    sym("ne", '\u{2260}', AtomClass::Rel),
    sym("neq", '\u{2260}', AtomClass::Rel),
    sym("equiv", '\u{2261}', AtomClass::Rel),
    sym("approx", '\u{2248}', AtomClass::Rel),
    sym("sim", '\u{223C}', AtomClass::Rel),
    sym("simeq", '\u{2243}', AtomClass::Rel),
    sym("cong", '\u{2245}', AtomClass::Rel),
    sym("propto", '\u{221D}', AtomClass::Rel),
    sym("ll", '\u{226A}', AtomClass::Rel),
    sym("gg", '\u{226B}', AtomClass::Rel),
    sym("prec", '\u{227A}', AtomClass::Rel),
    sym("preceq", '\u{2AAF}', AtomClass::Rel),
    sym("succ", '\u{227B}', AtomClass::Rel),
    sym("succeq", '\u{2AB0}', AtomClass::Rel),
    sym("in", '\u{2208}', AtomClass::Rel),
    sym("notin", '\u{2209}', AtomClass::Rel),
    sym("ni", '\u{220B}', AtomClass::Rel),
    sym("owns", '\u{220B}', AtomClass::Rel),
    sym("subset", '\u{2282}', AtomClass::Rel),
    sym("supset", '\u{2283}', AtomClass::Rel),
    sym("subseteq", '\u{2286}', AtomClass::Rel),
    sym("supseteq", '\u{2287}', AtomClass::Rel),
    sym("subsetneq", '\u{228A}', AtomClass::Rel),
    sym("supsetneq", '\u{228B}', AtomClass::Rel),
    sym("sqsubset", '\u{228F}', AtomClass::Rel),
    sym("sqsupset", '\u{2290}', AtomClass::Rel),
    sym("sqsubseteq", '\u{2291}', AtomClass::Rel),
    sym("sqsupseteq", '\u{2292}', AtomClass::Rel),
    sym("doteq", '\u{2250}', AtomClass::Rel),
    sym("asymp", '\u{224D}', AtomClass::Rel),
    sym("models", '\u{22A8}', AtomClass::Rel),
    sym("vdash", '\u{22A2}', AtomClass::Rel),
    sym("dashv", '\u{22A3}', AtomClass::Rel),
    sym("perp", '\u{22A5}', AtomClass::Rel),
    sym("parallel", '\u{2225}', AtomClass::Rel),
    sym("mid", '\u{2223}', AtomClass::Rel),
    sym("nmid", '\u{2224}', AtomClass::Rel),
    sym("nparallel", '\u{2226}', AtomClass::Rel),
    sym("to", '\u{2192}', AtomClass::Rel),
    sym("rightarrow", '\u{2192}', AtomClass::Rel),
    sym("leftarrow", '\u{2190}', AtomClass::Rel),
    sym("gets", '\u{2190}', AtomClass::Rel),
    sym("leftrightarrow", '\u{2194}', AtomClass::Rel),
    sym("Rightarrow", '\u{21D2}', AtomClass::Rel),
    sym("Leftarrow", '\u{21D0}', AtomClass::Rel),
    sym("Leftrightarrow", '\u{21D4}', AtomClass::Rel),
    sym("mapsto", '\u{21A6}', AtomClass::Rel),
    sym("longmapsto", '\u{27FC}', AtomClass::Rel),
    sym("longrightarrow", '\u{27F6}', AtomClass::Rel),
    sym("longleftarrow", '\u{27F5}', AtomClass::Rel),
    sym("longleftrightarrow", '\u{27F7}', AtomClass::Rel),
    sym("Longrightarrow", '\u{27F9}', AtomClass::Rel),
    sym("Longleftarrow", '\u{27F8}', AtomClass::Rel),
    sym("Longleftrightarrow", '\u{27FA}', AtomClass::Rel),
    sym("implies", '\u{27F9}', AtomClass::Rel),
    sym("iff", '\u{27FA}', AtomClass::Rel),
    sym("uparrow", '\u{2191}', AtomClass::Rel),
    sym("downarrow", '\u{2193}', AtomClass::Rel),
    sym("updownarrow", '\u{2195}', AtomClass::Rel),
    sym("Uparrow", '\u{21D1}', AtomClass::Rel),
    sym("Downarrow", '\u{21D3}', AtomClass::Rel),
    sym("Updownarrow", '\u{21D5}', AtomClass::Rel),
    sym("nearrow", '\u{2197}', AtomClass::Rel),
    sym("searrow", '\u{2198}', AtomClass::Rel),
    sym("swarrow", '\u{2199}', AtomClass::Rel),
    sym("nwarrow", '\u{2196}', AtomClass::Rel),
    sym("hookrightarrow", '\u{21AA}', AtomClass::Rel),
    sym("hookleftarrow", '\u{21A9}', AtomClass::Rel),
    sym("rightharpoonup", '\u{21C0}', AtomClass::Rel),
    sym("leftharpoonup", '\u{21BC}', AtomClass::Rel),
    sym("rightleftharpoons", '\u{21CC}', AtomClass::Rel),
    sym("triangleq", '\u{225C}', AtomClass::Rel),
    sym("therefore", '\u{2234}', AtomClass::Rel),
    sym("because", '\u{2235}', AtomClass::Rel),
    sym("lesssim", '\u{2272}', AtomClass::Rel),
    sym("gtrsim", '\u{2273}', AtomClass::Rel),
    sym("leqslant", '\u{2A7D}', AtomClass::Rel),
    sym("geqslant", '\u{2A7E}', AtomClass::Rel),
    // Ordinary symbols and delimiters.
    sym("infty", '\u{221E}', AtomClass::Ord),
    sym("partial", '\u{2202}', AtomClass::Ord),
    sym("nabla", '\u{2207}', AtomClass::Ord),
    sym("forall", '\u{2200}', AtomClass::Ord),
    sym("exists", '\u{2203}', AtomClass::Ord),
    sym("nexists", '\u{2204}', AtomClass::Ord),
    sym("emptyset", '\u{2205}', AtomClass::Ord),
    sym("varnothing", '\u{2205}', AtomClass::Ord),
    sym("aleph", '\u{2135}', AtomClass::Ord),
    sym("hbar", '\u{210F}', AtomClass::Ord),
    sym("ell", '\u{2113}', AtomClass::Ord),
    sym("Re", '\u{211C}', AtomClass::Ord),
    sym("Im", '\u{2111}', AtomClass::Ord),
    sym("wp", '\u{2118}', AtomClass::Ord),
    sym("angle", '\u{2220}', AtomClass::Ord),
    sym("measuredangle", '\u{2221}', AtomClass::Ord),
    sym("triangle", '\u{25B3}', AtomClass::Ord),
    sym("square", '\u{25A1}', AtomClass::Ord),
    sym("blacksquare", '\u{25A0}', AtomClass::Ord),
    sym("lozenge", '\u{25CA}', AtomClass::Ord),
    sym("diamondsuit", '\u{2662}', AtomClass::Ord),
    sym("heartsuit", '\u{2661}', AtomClass::Ord),
    sym("clubsuit", '\u{2663}', AtomClass::Ord),
    sym("spadesuit", '\u{2660}', AtomClass::Ord),
    sym("prime", '\u{2032}', AtomClass::Ord),
    sym("backprime", '\u{2035}', AtomClass::Ord),
    sym("degree", '\u{00B0}', AtomClass::Ord),
    sym("neg", '\u{00AC}', AtomClass::Ord),
    sym("lnot", '\u{00AC}', AtomClass::Ord),
    sym("top", '\u{22A4}', AtomClass::Ord),
    sym("bot", '\u{22A5}', AtomClass::Ord),
    sym("surd", '\u{221A}', AtomClass::Ord),
    sym("flat", '\u{266D}', AtomClass::Ord),
    sym("natural", '\u{266E}', AtomClass::Ord),
    sym("sharp", '\u{266F}', AtomClass::Ord),
    sym("checkmark", '\u{2713}', AtomClass::Ord),
    sym("mho", '\u{2127}', AtomClass::Ord),
    sym("imath", '\u{0131}', AtomClass::Ord),
    sym("jmath", '\u{0237}', AtomClass::Ord),
    sym("ldots", '\u{2026}', AtomClass::Ord),
    sym("dots", '\u{2026}', AtomClass::Ord),
    sym("cdots", '\u{22EF}', AtomClass::Ord),
    sym("vdots", '\u{22EE}', AtomClass::Ord),
    sym("ddots", '\u{22F1}', AtomClass::Ord),
    sym("langle", '\u{27E8}', AtomClass::Open),
    sym("rangle", '\u{27E9}', AtomClass::Close),
    sym("lfloor", '\u{230A}', AtomClass::Open),
    sym("rfloor", '\u{230B}', AtomClass::Close),
    sym("lceil", '\u{2308}', AtomClass::Open),
    sym("rceil", '\u{2309}', AtomClass::Close),
    sym("vert", '|', AtomClass::Ord),
    sym("Vert", '\u{2016}', AtomClass::Ord),
    sym("lvert", '|', AtomClass::Open),
    sym("rvert", '|', AtomClass::Close),
    sym("lVert", '\u{2016}', AtomClass::Open),
    sym("rVert", '\u{2016}', AtomClass::Close),
    sym("backslash", '\\', AtomClass::Ord),
    sym("lbrace", '{', AtomClass::Open),
    sym("rbrace", '}', AtomClass::Close),
    sym("lbrack", '[', AtomClass::Open),
    sym("rbrack", ']', AtomClass::Close),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Group,
    Bracket,
    Right,
    Equation,
    InlineDollar,
    DisplayDollar,
    InlineParen,
    DisplayBracket,
    Row,
}

impl Stop {
    const fn describe(self) -> &'static str {
        match self {
            Self::Group => "'}'",
            Self::Bracket => "']'",
            Self::Right => "\\right",
            Self::Equation => "\\end",
            Self::InlineDollar => "'$'",
            Self::DisplayDollar => "'$$'",
            Self::InlineParen => "\\)",
            Self::DisplayBracket => "\\]",
            Self::Row => "&, \\\\ or \\end",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineStop {
    Paragraph,
    Brace,
    Bracket,
    ListItem,
    BibliographyItem,
    TableCell,
}

#[derive(Debug, Clone)]
enum BlockStop {
    Document,
    Environment { name: String, open: (u32, u32) },
    ListItem,
}

struct Parser<'a> {
    src: String,
    pos: usize,
    line: u32,
    col: u32,
    depth: usize,
    math_nodes: usize,
    fonts: &'a Fonts,
    title: Option<Vec<Inline>>,
    author: Option<Vec<Inline>>,
    date: Option<Vec<Inline>>,
    document_env_open: bool,
    config: DocumentConfig,
    documentclass_seen: bool,
    chaptered: bool,
    current_text_size: f32,
    paragraph_max_size: f32,
}

impl<'a> Parser<'a> {
    fn new(src: &str, fonts: &'a Fonts) -> Self {
        Self {
            src: src.to_owned(),
            pos: 0,
            line: 1,
            col: 1,
            depth: 0,
            math_nodes: 0,
            fonts,
            title: None,
            author: None,
            date: None,
            document_env_open: false,
            config: DocumentConfig::default(),
            documentclass_seen: false,
            chaptered: false,
            current_text_size: 1.0,
            paragraph_max_size: 1.0,
        }
    }

    fn location(&self) -> (u32, u32) {
        (self.line, self.col)
    }

    fn error(&self, code: LatexErrorCode, message: impl Into<String>) -> LatexError {
        LatexError::at(code, self.line, self.col, message)
    }

    fn error_at(
        &self,
        code: LatexErrorCode,
        location: (u32, u32),
        message: impl Into<String>,
    ) -> LatexError {
        LatexError::at(code, location.0, location.1, message)
    }

    fn peek(&self) -> Option<char> {
        self.src
            .get(self.pos..)
            .and_then(|rest| rest.chars().next())
    }

    fn rest(&self) -> &str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn starts_with(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }

    fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line = self.line.saturating_add(1);
            self.col = 1;
        } else {
            self.col = self.col.saturating_add(1);
        }
        Some(ch)
    }

    fn at_command(&self, name: &str) -> bool {
        let Some(after_backslash) = self.rest().strip_prefix('\\') else {
            return false;
        };
        let Some(after_name) = after_backslash.strip_prefix(name) else {
            return false;
        };
        if name
            .chars()
            .last()
            .is_some_and(|ch| ch.is_ascii_alphabetic())
        {
            !after_name
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic())
        } else {
            true
        }
    }

    fn read_command(&mut self) -> Result<(String, (u32, u32)), LatexError> {
        let location = self.location();
        match self.peek() {
            Some('\\') => {
                self.bump();
            }
            _ => {
                return Err(self.error_at(
                    LatexErrorCode::UnexpectedToken,
                    location,
                    "expected a backslash command",
                ));
            }
        }
        let Some(first) = self.peek() else {
            return Err(self.error_at(
                LatexErrorCode::MissingArgument,
                location,
                "command name expected after '\\'",
            ));
        };
        if first.is_ascii_alphabetic() {
            let mut name = String::new();
            while let Some(ch) = self.peek() {
                if ch.is_ascii_alphabetic() {
                    name.push(ch);
                    self.bump();
                } else {
                    break;
                }
            }
            Ok((name, location))
        } else {
            self.bump();
            Ok((first.to_string(), location))
        }
    }

    fn consume_command(&mut self, expected: &str) -> Result<(), LatexError> {
        let location = self.location();
        let (name, _) = self.read_command()?;
        if name == expected {
            Ok(())
        } else {
            Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                location,
                format!("expected \\{expected}, found \\{name}"),
            ))
        }
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            match self.peek() {
                Some(' ') | Some('\t') | Some('\n') => {
                    self.bump();
                }
                Some('%') => {
                    while let Some(ch) = self.peek() {
                        if ch == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                _ => break,
            }
        }
    }

    /// Consumes whitespace and comments in text mode, returning whether any
    /// whitespace was seen and how many logical newlines it contained.
    fn consume_text_whitespace(&mut self) -> (bool, u32) {
        let mut any = false;
        let mut newlines = 0_u32;
        loop {
            match self.peek() {
                Some(' ') | Some('\t') => {
                    any = true;
                    self.bump();
                }
                Some('\n') => {
                    any = true;
                    newlines = newlines.saturating_add(1);
                    self.bump();
                }
                Some('%') => {
                    while let Some(ch) = self.peek() {
                        if ch == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                _ => break,
            }
        }
        (any, newlines)
    }

    fn expect_open_brace(&mut self) -> Result<(), LatexError> {
        self.skip_ws_and_comments();
        match self.peek() {
            Some('{') => {
                self.bump();
                Ok(())
            }
            _ => Err(self.error(
                LatexErrorCode::MissingArgument,
                "expected '{' after command",
            )),
        }
    }

    fn expect_char(&mut self, expected: char, code: LatexErrorCode) -> Result<(), LatexError> {
        match self.peek() {
            Some(ch) if ch == expected => {
                self.bump();
                Ok(())
            }
            Some(ch) => Err(self.error(code, format!("expected '{expected}', found '{ch}'"))),
            None => Err(self.error(code, format!("expected '{expected}', found end of input"))),
        }
    }

    fn skip_optional_bracket(&mut self) -> Result<(), LatexError> {
        if self.peek() != Some('[') {
            return Ok(());
        }
        let location = self.location();
        self.bump();
        loop {
            match self.peek() {
                Some(']') => {
                    self.bump();
                    return Ok(());
                }
                Some(_) => {
                    self.bump();
                }
                None => {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        "unterminated optional argument",
                    ));
                }
            }
        }
    }

    fn count_node(&mut self) -> Result<(), LatexError> {
        self.math_nodes = self.math_nodes.saturating_add(1);
        if self.math_nodes > MAX_MATH_NODES {
            return Err(self.error(
                LatexErrorCode::LayoutLimit,
                format!("formula exceeds {MAX_MATH_NODES} math nodes"),
            ));
        }
        Ok(())
    }

    fn enter_depth(&mut self) -> Result<(), LatexError> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > MAX_NESTING_DEPTH {
            return Err(self.error(
                LatexErrorCode::TooDeep,
                format!("nesting exceeds {MAX_NESTING_DEPTH} levels"),
            ));
        }
        Ok(())
    }

    fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn validate_text_char(&self, ch: char) -> Result<(), LatexError> {
        bidi::validate_text_char(self.fonts, ch)
            .map_err(|message| self.error(LatexErrorCode::UnsupportedCharacter, message))
    }

    fn parse_env_name(&mut self) -> Result<String, LatexError> {
        self.skip_ws_and_comments();
        let location = self.location();
        if self.peek() != Some('{') {
            return Err(self.error_at(
                LatexErrorCode::MissingArgument,
                location,
                "expected an environment name in braces",
            ));
        }
        self.bump();
        let mut name = String::new();
        loop {
            match self.peek() {
                Some('}') => {
                    self.bump();
                    break;
                }
                Some(ch) if ch.is_ascii_alphanumeric() || ch == '*' => {
                    if name.len() >= 32 {
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            location,
                            "environment name is too long",
                        ));
                    }
                    name.push(ch);
                    self.bump();
                }
                Some(ch) => {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        format!("invalid character '{ch}' in environment name"),
                    ));
                }
                None => {
                    return Err(self.error_at(
                        LatexErrorCode::MissingArgument,
                        location,
                        "unterminated environment name",
                    ));
                }
            }
        }
        if name.is_empty() {
            return Err(self.error_at(
                LatexErrorCode::MissingArgument,
                location,
                "empty environment name",
            ));
        }
        Ok(name)
    }

    fn parse_document(&mut self) -> Result<Document, LatexError> {
        self.parse_preamble()?;
        let blocks = self.parse_blocks(&BlockStop::Document, 0)?;
        Ok(Document {
            config: self.config,
            blocks,
        })
    }

    fn parse_preamble(&mut self) -> Result<(), LatexError> {
        loop {
            self.skip_ws_and_comments();
            if self.at_command("documentclass") {
                let location = self.location();
                self.read_command()?;
                if self.documentclass_seen {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        "duplicate \\documentclass",
                    ));
                }
                self.documentclass_seen = true;
                let options = self.read_optional_bracket(location, "document class options")?;
                let class = self.read_raw_argument(location, "document class")?;
                let class = class.trim();
                match class {
                    "article" => {
                        self.chaptered = false;
                        self.config.chaptered = false;
                    }
                    "report" => {
                        self.chaptered = true;
                        self.config.chaptered = true;
                    }
                    _ => {
                        return Err(self.error_at(
                            LatexErrorCode::UnsupportedCommand,
                            location,
                            format!(
                                "unsupported document class '{class}'; only article and report are supported"
                            ),
                        ));
                    }
                }
                if let Some(options) = options {
                    for option in options
                        .split(',')
                        .map(str::trim)
                        .filter(|opt| !opt.is_empty())
                    {
                        match option {
                            "10pt" => self.config.body_size = 10.0,
                            "11pt" => self.config.body_size = 11.0,
                            "12pt" => self.config.body_size = 12.0,
                            "a4paper" => {}
                            other => {
                                return Err(self.error_at(
                                    LatexErrorCode::UnsupportedCommand,
                                    location,
                                    format!("unsupported document class option '{other}'"),
                                ));
                            }
                        }
                    }
                }
                continue;
            }
            if self.at_command("usepackage") {
                let location = self.location();
                self.read_command()?;
                let options = self.read_optional_bracket(location, "package options")?;
                let packages = self.read_raw_argument(location, "package list")?;
                let mut names: Vec<&str> = Vec::new();
                for package in packages.split(',').map(str::trim) {
                    if package.is_empty() {
                        continue;
                    }
                    if !SUPPORTED_PACKAGES.contains(&package) {
                        return Err(self.error_at(
                            LatexErrorCode::UnsupportedCommand,
                            location,
                            format!("unsupported package '{package}'"),
                        ));
                    }
                    names.push(package);
                }
                if names.is_empty() {
                    return Err(self.error_at(
                        LatexErrorCode::MissingArgument,
                        location,
                        "empty \\usepackage list",
                    ));
                }
                if names.contains(&"geometry") {
                    if let Some(options) = options {
                        self.apply_geometry(&options, location)?;
                    }
                }
                continue;
            }
            if self.at_command("geometry") {
                let location = self.location();
                self.read_command()?;
                let spec = self.read_raw_argument(location, "geometry settings")?;
                self.apply_geometry(&spec, location)?;
                continue;
            }
            if self.at_command("title") || self.at_command("author") || self.at_command("date") {
                let (name, location) = self.read_command()?;
                self.skip_ws_and_comments();
                if self.peek() != Some('{') {
                    return Err(self.error_at(
                        LatexErrorCode::MissingArgument,
                        location,
                        format!("expected '{{' after \\{name}"),
                    ));
                }
                self.expect_open_brace()?;
                let value = self.parse_inline(TextStyle::default(), InlineStop::Brace, 0)?;
                match name.as_str() {
                    "title" => self.title = Some(value),
                    "author" => self.author = Some(value),
                    _ => self.date = Some(value),
                }
                continue;
            }
            if self.at_ignored_preamble_command() {
                self.skip_ignored_preamble_command()?;
                continue;
            }
            break;
        }
        Ok(())
    }

    fn at_ignored_preamble_command(&self) -> bool {
        [
            "onehalfspacing",
            "doublespacing",
            "singlespacing",
            "pagestyle",
            "thispagestyle",
            "fancyhf",
            "fancyhead",
            "fancyfoot",
            "hypersetup",
            "setlength",
            "addtolength",
            "graphicspath",
            "lstset",
            "captionsetup",
            "setlist",
            "setcounter",
            "renewcommand",
            "newcommand",
            "providecommand",
        ]
        .iter()
        .any(|name| self.at_command(name))
    }

    fn skip_ignored_preamble_command(&mut self) -> Result<(), LatexError> {
        let (name, location) = self.read_command()?;
        match name.as_str() {
            "onehalfspacing" | "doublespacing" | "singlespacing" => {}
            "pagestyle" | "thispagestyle" | "hypersetup" | "graphicspath" | "lstset"
            | "captionsetup" | "setlist" => {
                self.skip_brace_group_raw(location, &name)?;
            }
            "fancyhf" | "fancyhead" | "fancyfoot" => {
                if self.peek() == Some('[') {
                    self.skip_optional_bracket()?;
                } else {
                    self.skip_ws_and_comments();
                    if self.peek() == Some('[') {
                        self.skip_optional_bracket()?;
                    }
                }
                self.skip_brace_group_raw(location, &name)?;
            }
            "setlength" | "addtolength" => {
                self.skip_brace_group_raw(location, &name)?;
                self.skip_brace_group_raw(location, &name)?;
            }
            "setcounter" => {
                self.skip_brace_group_raw(location, &name)?;
                self.skip_brace_group_raw(location, &name)?;
            }
            "renewcommand" | "newcommand" | "providecommand" => {
                if self.peek() == Some('*') {
                    self.bump();
                }
                self.skip_brace_group_raw(location, &name)?;
                if self.peek() == Some('[') {
                    self.skip_optional_bracket()?;
                    if self.peek() == Some('[') {
                        self.skip_optional_bracket()?;
                    }
                }
                self.skip_brace_group_raw(location, &name)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Skips a balanced `{...}` group without interpreting its content.
    fn skip_brace_group_raw(
        &mut self,
        command_location: (u32, u32),
        command: &str,
    ) -> Result<(), LatexError> {
        self.skip_ws_and_comments();
        let open = self.location();
        if self.peek() != Some('{') {
            return Err(self.error_at(
                LatexErrorCode::MissingArgument,
                command_location,
                format!("expected '{{' after \\{command}"),
            ));
        }
        self.bump();
        let mut depth = 0_usize;
        loop {
            match self.peek() {
                Some('{') => {
                    depth = depth.saturating_add(1);
                    self.bump();
                }
                Some('}') => {
                    self.bump();
                    if depth == 0 {
                        return Ok(());
                    }
                    depth -= 1;
                }
                Some('\\') => {
                    self.bump();
                    if self.peek().is_some() {
                        self.bump();
                    }
                }
                Some(_) => {
                    self.bump();
                }
                None => {
                    return Err(self.error_at(
                        LatexErrorCode::UnbalancedGroup,
                        open,
                        format!("missing '}}' after \\{command}"),
                    ));
                }
            }
        }
    }

    fn read_optional_bracket(
        &mut self,
        command_location: (u32, u32),
        what: &str,
    ) -> Result<Option<String>, LatexError> {
        self.skip_ws_and_comments();
        if self.peek() != Some('[') {
            return Ok(None);
        }
        let open = self.location();
        self.bump();
        let mut out = String::new();
        loop {
            match self.peek() {
                Some(']') => {
                    self.bump();
                    return Ok(Some(out));
                }
                Some('{' | '}') => {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        self.location(),
                        format!("unexpected brace inside {what}"),
                    ));
                }
                Some('\\') => {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCommand,
                        command_location,
                        format!("commands are not allowed in {what}"),
                    ));
                }
                Some(ch) => {
                    out.push(ch);
                    self.bump();
                }
                None => {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        open,
                        format!("unterminated optional argument for {what}"),
                    ));
                }
            }
        }
    }

    fn read_raw_argument(
        &mut self,
        command_location: (u32, u32),
        what: &str,
    ) -> Result<String, LatexError> {
        self.skip_ws_and_comments();
        let open = self.location();
        match self.peek() {
            Some('{') => {
                self.bump();
            }
            _ => {
                return Err(self.error_at(
                    LatexErrorCode::MissingArgument,
                    command_location,
                    format!("expected '{{' for {what}"),
                ));
            }
        }
        let mut out = String::new();
        loop {
            match self.peek() {
                Some('}') => {
                    self.bump();
                    return Ok(out);
                }
                Some('{') => {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        self.location(),
                        format!("nested braces are not allowed in {what}"),
                    ));
                }
                Some('\\') => {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCommand,
                        self.location(),
                        format!("commands are not allowed in {what}"),
                    ));
                }
                Some(ch) => {
                    out.push(ch);
                    self.bump();
                }
                None => {
                    return Err(self.error_at(
                        LatexErrorCode::UnbalancedGroup,
                        open,
                        format!("missing '}}' after {what}"),
                    ));
                }
            }
        }
    }

    fn apply_geometry(&mut self, spec: &str, location: (u32, u32)) -> Result<(), LatexError> {
        for item in spec
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
        {
            let Some((key, raw_value)) = item.split_once('=') else {
                return Err(self.error_at(
                    LatexErrorCode::UnexpectedToken,
                    location,
                    format!("invalid geometry setting '{item}'"),
                ));
            };
            let key = key.trim().to_ascii_lowercase();
            let value = parse_length(raw_value.trim(), self.config.body_size).ok_or_else(|| {
                self.error_at(
                    LatexErrorCode::UnexpectedToken,
                    location,
                    format!("invalid geometry length '{}'", raw_value.trim()),
                )
            })?;
            match key.as_str() {
                "margin" => {
                    self.config.margin_left = value;
                    self.config.margin_right = value;
                    self.config.margin_top = value;
                    self.config.margin_bottom = value;
                }
                "hmargin" => {
                    self.config.margin_left = value;
                    self.config.margin_right = value;
                }
                "vmargin" => {
                    self.config.margin_top = value;
                    self.config.margin_bottom = value;
                }
                "left" => self.config.margin_left = value,
                "right" => self.config.margin_right = value,
                "top" => self.config.margin_top = value,
                "bottom" => self.config.margin_bottom = value,
                _ => {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCommand,
                        location,
                        format!("unsupported geometry option '{key}'"),
                    ));
                }
            }
        }
        if self.config.margin_left + self.config.margin_right > 450.0
            || self.config.margin_top + self.config.margin_bottom > 650.0
        {
            return Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                location,
                "margins leave too little printable area",
            ));
        }
        Ok(())
    }

    fn parse_blocks(&mut self, stop: &BlockStop, depth: usize) -> Result<Vec<Block>, LatexError> {
        let mut blocks = Vec::new();
        let mut no_indent_next = false;
        loop {
            self.skip_ws_and_comments();
            if self.at_end() {
                match stop {
                    BlockStop::Document => {
                        if self.document_env_open {
                            return Err(self.error(
                                LatexErrorCode::UnbalancedGroup,
                                "missing \\end{document}",
                            ));
                        }
                        break;
                    }
                    BlockStop::Environment { name, open } => {
                        return Err(self.error_at(
                            LatexErrorCode::UnbalancedGroup,
                            *open,
                            format!("missing \\end{{{name}}}"),
                        ));
                    }
                    BlockStop::ListItem => break,
                }
            }
            if matches!(stop, BlockStop::ListItem)
                && (self.at_command("item") || self.at_command("end"))
            {
                break;
            }
            if self.at_command("end") {
                let close_location = self.location();
                self.read_command()?;
                let name = self.parse_env_name()?;
                match stop {
                    BlockStop::Document => {
                        if name == "document" {
                            self.document_env_open = false;
                            break;
                        }
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            close_location,
                            format!("unexpected \\end{{{name}}}"),
                        ));
                    }
                    BlockStop::Environment { name: expected, .. } => {
                        if name == *expected {
                            break;
                        }
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            close_location,
                            format!("expected \\end{{{expected}}}, found \\end{{{name}}}"),
                        ));
                    }
                    BlockStop::ListItem => {
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            close_location,
                            format!("unexpected \\end{{{name}}}"),
                        ));
                    }
                }
            }
            if self.at_command("item") {
                return Err(self.error(
                    LatexErrorCode::UnexpectedToken,
                    "\\item is only allowed inside itemize, enumerate or description",
                ));
            }
            if self.at_command("noindent") {
                self.read_command()?;
                no_indent_next = true;
                continue;
            }
            if self.starts_with("$$") {
                self.bump();
                self.bump();
                let nodes = self.parse_math_list(Stop::DisplayDollar, 0)?;
                self.skip_ws_and_comments();
                if !self.starts_with("$$") {
                    return Err(self.error(LatexErrorCode::UnbalancedMath, "expected closing '$$'"));
                }
                self.bump();
                self.bump();
                if nodes.is_empty() {
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "empty display math is not allowed",
                    ));
                }
                blocks.push(Block::DisplayMath(MathBlock {
                    layout: DisplayLayout::Single,
                    numbered: false,
                    rows: vec![vec![nodes]],
                }));
                no_indent_next = false;
                continue;
            }
            if self.at_command("[") {
                let location = self.location();
                self.read_command()?;
                let nodes = self.parse_math_list(Stop::DisplayBracket, 0)?;
                self.skip_ws_and_comments();
                if !self.at_command("]") {
                    return Err(self.error_at(
                        LatexErrorCode::UnbalancedMath,
                        location,
                        "expected closing \\]",
                    ));
                }
                self.read_command()?;
                if nodes.is_empty() {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        "empty display math is not allowed",
                    ));
                }
                blocks.push(Block::DisplayMath(MathBlock {
                    layout: DisplayLayout::Single,
                    numbered: false,
                    rows: vec![vec![nodes]],
                }));
                no_indent_next = false;
                continue;
            }
            if self.starts_with("\\begin{") {
                let location = self.location();
                self.read_command()?;
                let env = self.parse_env_name()?;
                if env == "document" && !matches!(stop, BlockStop::Document) {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        "\\begin{document} is only allowed at top level",
                    ));
                }
                if let Some(block) = self.parse_block_environment(&env, location, depth)? {
                    blocks.push(block);
                }
                no_indent_next = false;
                continue;
            }
            if self.at_command("chapter") && self.chaptered
                || self.at_command("section")
                || self.at_command("subsection")
                || self.at_command("subsubsection")
                || self.at_command("paragraph")
                || self.at_command("subparagraph")
            {
                blocks.push(self.parse_heading()?);
                no_indent_next = false;
                continue;
            }
            if self.at_command("maketitle") {
                self.read_command()?;
                if let Some(block) = self.build_title_block() {
                    blocks.push(block);
                }
                no_indent_next = false;
                continue;
            }
            if self.at_command("tableofcontents") {
                self.read_command()?;
                blocks.push(Block::TableOfContents);
                no_indent_next = false;
                continue;
            }
            if self.at_command("listoftables") {
                self.read_command()?;
                blocks.push(Block::ListOfTables);
                no_indent_next = false;
                continue;
            }
            if self.at_command("listoffigures") {
                self.read_command()?;
                no_indent_next = false;
                continue;
            }
            if self.at_command("appendix") {
                self.read_command()?;
                blocks.push(Block::Appendix);
                no_indent_next = false;
                continue;
            }
            if self.at_command("vspace") {
                let location = self.location();
                self.read_command()?;
                if self.peek() == Some('*') {
                    self.bump();
                }
                let raw = self.read_raw_argument(location, "vertical space")?;
                let amount = parse_length(&raw, self.config.body_size).ok_or_else(|| {
                    self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        format!("invalid vertical space '{raw}'"),
                    )
                })?;
                blocks.push(Block::VerticalSpace(amount));
                no_indent_next = false;
                continue;
            }
            if self.at_command("vfill") {
                self.read_command()?;
                blocks.push(Block::VerticalSpace(6.0 * self.config.body_size));
                no_indent_next = false;
                continue;
            }
            if self.at_command("newpage")
                || self.at_command("clearpage")
                || self.at_command("pagebreak")
            {
                self.read_command()?;
                self.skip_optional_bracket()?;
                blocks.push(Block::PageBreak);
                no_indent_next = false;
                continue;
            }
            if self.at_command("par") {
                self.read_command()?;
                continue;
            }
            if self.peek() == Some('}') {
                return Err(self.error(
                    LatexErrorCode::UnexpectedToken,
                    "unexpected '}' with no matching '{'",
                ));
            }

            let start = self.pos;
            let inlines = self.parse_inline(TextStyle::default(), InlineStop::Paragraph, depth)?;
            let paragraph_no_indent = no_indent_next;
            no_indent_next = false;
            if !inlines.is_empty() {
                blocks.push(Block::Paragraph {
                    content: inlines,
                    no_indent: paragraph_no_indent,
                });
            }
            if self.pos == start {
                return Err(self.error(
                    LatexErrorCode::UnexpectedToken,
                    "unexpected token at top level",
                ));
            }
        }
        Ok(blocks)
    }

    fn build_title_block(&self) -> Option<Block> {
        let title = self.title.clone().unwrap_or_default();
        let author = self.author.clone();
        let date = self.date.clone();
        if title.is_empty() && author.is_none() && date.is_none() {
            return None;
        }
        Some(Block::Title {
            title,
            author,
            date,
        })
    }

    fn parse_block_environment(
        &mut self,
        env: &str,
        location: (u32, u32),
        depth: usize,
    ) -> Result<Option<Block>, LatexError> {
        match env {
            "document" => {
                if self.document_env_open {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        "nested \\begin{document} is not allowed",
                    ));
                }
                self.document_env_open = true;
                Ok(None)
            }
            "equation" | "equation*" => {
                let body = self.parse_math_list(Stop::Equation, 0)?;
                self.expect_end_environment(env, location)?;
                if body.is_empty() {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        format!("empty {env} environment"),
                    ));
                }
                Ok(Some(Block::DisplayMath(MathBlock {
                    layout: DisplayLayout::Single,
                    numbered: env == "equation",
                    rows: vec![vec![body]],
                })))
            }
            "align" | "align*" | "gather" | "gather*" => {
                let allow_amp = env.starts_with("align");
                let rows = self.parse_env_rows(env, 0, allow_amp)?;
                if rows.iter().all(|row| row.iter().all(Vec::is_empty)) {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        format!("empty {env} environment"),
                    ));
                }
                let layout = if allow_amp {
                    DisplayLayout::Align
                } else {
                    DisplayLayout::Gather
                };
                Ok(Some(Block::DisplayMath(MathBlock {
                    layout,
                    numbered: !env.ends_with('*'),
                    rows,
                })))
            }
            "itemize" => self
                .parse_list(ListKind::Itemize, env, location, depth)
                .map(Some),
            "enumerate" => self
                .parse_list(ListKind::Enumerate, env, location, depth)
                .map(Some),
            "description" => self
                .parse_list(ListKind::Description, env, location, depth)
                .map(Some),
            "quote" | "quotation" | "center" | "flushleft" | "abstract" => {
                self.enter_depth()?;
                let parsed = self.parse_blocks(
                    &BlockStop::Environment {
                        name: env.to_owned(),
                        open: location,
                    },
                    depth,
                );
                self.leave_depth();
                let blocks = parsed?;
                match env {
                    "center" => Ok(Some(Block::Center(blocks))),
                    "flushleft" => Ok(Some(Block::FlushLeft(blocks))),
                    "abstract" => Ok(Some(Block::Abstract(blocks))),
                    _ => Ok(Some(Block::Quote(blocks))),
                }
            }
            "titlepage" => self.parse_titlepage(location, depth).map(Some),
            "thebibliography" => self.parse_bibliography(location, depth).map(Some),
            "table" => self.parse_table_environment(location, depth).map(Some),
            _ => Err(self.error_at(
                LatexErrorCode::UnsupportedEnvironment,
                location,
                format!("unsupported environment '{env}'"),
            )),
        }
    }

    fn parse_titlepage(&mut self, open: (u32, u32), depth: usize) -> Result<Block, LatexError> {
        self.enter_depth()?;
        let result = self.parse_titlepage_inner(open, depth);
        self.leave_depth();
        result
    }

    fn parse_titlepage_inner(
        &mut self,
        open: (u32, u32),
        depth: usize,
    ) -> Result<Block, LatexError> {
        let mut items: Vec<TitlePageItem> = Vec::new();
        loop {
            self.skip_ws_and_comments();
            if self.at_end() {
                return Err(self.error_at(
                    LatexErrorCode::UnbalancedGroup,
                    open,
                    "missing \\end{titlepage}",
                ));
            }
            if self.at_command("end") {
                let close_location = self.location();
                self.read_command()?;
                let name = self.parse_env_name()?;
                if name != "titlepage" {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        close_location,
                        format!("expected \\end{{titlepage}}, found \\end{{{name}}}"),
                    ));
                }
                break;
            }
            if self.at_command("centering") || self.at_command("raggedright") {
                self.read_command()?;
                continue;
            }
            if self.at_command("vfill") {
                self.read_command()?;
                items.push(TitlePageItem::Space(6.0 * self.config.body_size));
                continue;
            }
            if self.at_command("vspace") {
                let location = self.location();
                self.read_command()?;
                if self.peek() == Some('*') {
                    self.bump();
                }
                let raw = self.read_raw_argument(location, "vertical space")?;
                let amount = parse_length(&raw, self.config.body_size).ok_or_else(|| {
                    self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        format!("invalid vertical space '{raw}'"),
                    )
                })?;
                items.push(TitlePageItem::Space(amount));
                continue;
            }
            if self.at_command("begin") {
                let location = self.location();
                self.read_command()?;
                let env = self.parse_env_name()?;
                if env == "flushleft" {
                    self.parse_titlepage_flushleft(location, depth, false, &mut items)?;
                    continue;
                }
                if env == "center" {
                    self.parse_titlepage_flushleft(location, depth, true, &mut items)?;
                    continue;
                }
                return Err(self.error_at(
                    LatexErrorCode::UnsupportedEnvironment,
                    location,
                    format!("environment '{env}' is not allowed inside titlepage"),
                ));
            }
            let start = self.pos;
            self.current_text_size = 1.0;
            self.paragraph_max_size = 1.0;
            let inlines = self.parse_inline(TextStyle::default(), InlineStop::Paragraph, depth)?;
            if !inlines.is_empty() {
                items.push(TitlePageItem::Paragraph {
                    content: inlines,
                    size_factor: self.paragraph_max_size,
                    center: true,
                });
            }
            if self.pos == start {
                return Err(self.error(
                    LatexErrorCode::UnexpectedToken,
                    "unexpected token in titlepage",
                ));
            }
        }
        Ok(Block::TitlePage(items))
    }

    fn parse_titlepage_flushleft(
        &mut self,
        open: (u32, u32),
        depth: usize,
        center: bool,
        items: &mut Vec<TitlePageItem>,
    ) -> Result<(), LatexError> {
        let env = if center { "center" } else { "flushleft" };
        self.enter_depth()?;
        let result = (|| -> Result<(), LatexError> {
            loop {
                self.skip_ws_and_comments();
                if self.at_end() {
                    return Err(self.error_at(
                        LatexErrorCode::UnbalancedGroup,
                        open,
                        format!("missing \\end{{{env}}}"),
                    ));
                }
                if self.at_command("end") {
                    let close_location = self.location();
                    self.read_command()?;
                    let name = self.parse_env_name()?;
                    if name != env {
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            close_location,
                            format!("expected \\end{{{env}}}, found \\end{{{name}}}"),
                        ));
                    }
                    return Ok(());
                }
                if self.at_command("vspace") {
                    let location = self.location();
                    self.read_command()?;
                    if self.peek() == Some('*') {
                        self.bump();
                    }
                    let raw = self.read_raw_argument(location, "vertical space")?;
                    let amount = parse_length(&raw, self.config.body_size).ok_or_else(|| {
                        self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            location,
                            format!("invalid vertical space '{raw}'"),
                        )
                    })?;
                    items.push(TitlePageItem::Space(amount));
                    continue;
                }
                if self.at_command("vfill") {
                    self.read_command()?;
                    items.push(TitlePageItem::Space(6.0 * self.config.body_size));
                    continue;
                }
                let start = self.pos;
                self.current_text_size = 1.0;
                self.paragraph_max_size = 1.0;
                let inlines =
                    self.parse_inline(TextStyle::default(), InlineStop::Paragraph, depth)?;
                if !inlines.is_empty() {
                    items.push(TitlePageItem::Paragraph {
                        content: inlines,
                        size_factor: self.paragraph_max_size,
                        center,
                    });
                }
                if self.pos == start {
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        format!("unexpected token in {env}"),
                    ));
                }
            }
        })();
        self.leave_depth();
        result
    }

    fn parse_bibliography(&mut self, open: (u32, u32), depth: usize) -> Result<Block, LatexError> {
        self.enter_depth()?;
        let result = self.parse_bibliography_inner(open, depth);
        self.leave_depth();
        result
    }

    fn parse_bibliography_inner(
        &mut self,
        open: (u32, u32),
        depth: usize,
    ) -> Result<Block, LatexError> {
        let _ = self.read_raw_argument(open, "thebibliography label width")?;
        let mut entries: Vec<Vec<Inline>> = Vec::new();
        loop {
            self.skip_ws_and_comments();
            if self.at_end() {
                return Err(self.error_at(
                    LatexErrorCode::UnbalancedGroup,
                    open,
                    "missing \\end{thebibliography}",
                ));
            }
            if self.at_command("end") {
                let close_location = self.location();
                self.read_command()?;
                let name = self.parse_env_name()?;
                if name != "thebibliography" {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        close_location,
                        format!("expected \\end{{thebibliography}}, found \\end{{{name}}}"),
                    ));
                }
                break;
            }
            if self.at_command("bibitem") {
                let location = self.location();
                self.read_command()?;
                if self.peek() == Some('[') {
                    self.skip_optional_bracket()?;
                }
                let _ = self.read_raw_argument(location, "bibitem key")?;
                let content =
                    self.parse_inline(TextStyle::default(), InlineStop::BibliographyItem, depth)?;
                entries.push(content);
                continue;
            }
            return Err(self.error(
                LatexErrorCode::UnexpectedToken,
                "thebibliography only supports \\bibitem entries",
            ));
        }
        Ok(Block::Bibliography(entries))
    }

    fn parse_table_environment(
        &mut self,
        open: (u32, u32),
        depth: usize,
    ) -> Result<Block, LatexError> {
        self.enter_depth()?;
        let result = self.parse_table_inner(open, depth);
        self.leave_depth();
        result
    }

    fn parse_table_inner(&mut self, open: (u32, u32), depth: usize) -> Result<Block, LatexError> {
        if let Some(placement) = self.read_optional_bracket(open, "table placement")? {
            let valid = placement
                .chars()
                .all(|ch| ch.is_whitespace() || matches!(ch, 'h' | 't' | 'b' | 'p' | '!' | 'H'));
            if !valid {
                return Err(self.error_at(
                    LatexErrorCode::UnexpectedToken,
                    open,
                    format!("unsupported table placement '{placement}'"),
                ));
            }
        }
        let mut caption: Option<Vec<Inline>> = None;
        let mut tabular: Option<TableBlock> = None;
        loop {
            self.skip_ws_and_comments();
            if self.at_end() {
                return Err(self.error_at(
                    LatexErrorCode::UnbalancedGroup,
                    open,
                    "missing \\end{table}",
                ));
            }
            if self.at_command("end") {
                let close_location = self.location();
                self.read_command()?;
                let name = self.parse_env_name()?;
                if name != "table" {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        close_location,
                        format!("expected \\end{{table}}, found \\end{{{name}}}"),
                    ));
                }
                break;
            }
            if self.at_command("centering") {
                self.read_command()?;
                continue;
            }
            if self.at_command("caption") {
                let location = self.location();
                self.read_command()?;
                let _short = self.read_optional_bracket(location, "caption short form")?;
                self.expect_open_brace()?;
                let content = self.parse_inline(TextStyle::default(), InlineStop::Brace, depth)?;
                if content.is_empty() {
                    return Err(self.error_at(
                        LatexErrorCode::MissingArgument,
                        location,
                        "caption text is empty",
                    ));
                }
                if caption.is_some() {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        "multiple \\caption commands in one table",
                    ));
                }
                caption = Some(content);
                continue;
            }
            if self.at_command("label") {
                let location = self.location();
                self.read_command()?;
                let _ = self.read_raw_argument(location, "label")?;
                continue;
            }
            if self.at_command("begin") {
                let location = self.location();
                self.read_command()?;
                let env = self.parse_env_name()?;
                if env != "tabular" {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedEnvironment,
                        location,
                        format!(
                            "environment '{env}' is not allowed inside table; only tabular is supported"
                        ),
                    ));
                }
                if tabular.is_some() {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        location,
                        "multiple tabular environments in one table",
                    ));
                }
                tabular = Some(self.parse_tabular(location, depth)?);
                continue;
            }
            return Err(self.error(
                LatexErrorCode::UnexpectedToken,
                "table environment only supports \\centering, \\caption and tabular",
            ));
        }
        let Some(tabular) = tabular else {
            return Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                open,
                "table environment requires a tabular",
            ));
        };
        Ok(Block::Table(TableBlock {
            caption,
            columns: tabular.columns,
            rows: tabular.rows,
        }))
    }

    fn parse_tabular(&mut self, open: (u32, u32), depth: usize) -> Result<TableBlock, LatexError> {
        let _position = self.read_optional_bracket(open, "tabular position")?;
        let spec = self.read_raw_argument(open, "tabular column specification")?;
        let mut columns: Vec<ColumnAlign> = Vec::new();
        for ch in spec.chars() {
            match ch {
                'l' => columns.push(ColumnAlign::Left),
                'c' => columns.push(ColumnAlign::Center),
                'r' => columns.push(ColumnAlign::Right),
                ch if ch.is_whitespace() => {}
                other => {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        open,
                        format!(
                            "unsupported tabular column specifier '{other}'; only l, c and r are supported"
                        ),
                    ));
                }
            }
        }
        if columns.is_empty() {
            return Err(self.error_at(
                LatexErrorCode::MissingArgument,
                open,
                "tabular column specification is empty",
            ));
        }
        if columns.len() > MAX_TABLE_COLUMNS {
            return Err(self.error_at(
                LatexErrorCode::LayoutLimit,
                open,
                format!("tabular exceeds {MAX_TABLE_COLUMNS} columns"),
            ));
        }
        let ncols = columns.len();
        let mut rows: Vec<TableRow> = Vec::new();
        let mut data_rows = 0_usize;
        loop {
            self.skip_ws_and_comments();
            if self.at_end() {
                return Err(self.error_at(
                    LatexErrorCode::UnbalancedGroup,
                    open,
                    "missing \\end{tabular}",
                ));
            }
            if self.at_command("end") {
                let close_location = self.location();
                self.read_command()?;
                let name = self.parse_env_name()?;
                if name != "tabular" {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        close_location,
                        format!("expected \\end{{tabular}}, found \\end{{{name}}}"),
                    ));
                }
                break;
            }
            if self.at_command("toprule")
                || self.at_command("midrule")
                || self.at_command("bottomrule")
            {
                let (name, location) = self.read_command()?;
                let _ = self.read_optional_bracket(location, "rule width")?;
                let rule = match name.as_str() {
                    "toprule" => TableRule::Top,
                    "midrule" => TableRule::Mid,
                    _ => TableRule::Bottom,
                };
                rows.push(TableRow::Rule(rule));
                continue;
            }
            if self.at_command("hline") {
                self.read_command()?;
                rows.push(TableRow::Rule(TableRule::Mid));
                continue;
            }
            if self.starts_with("\\\\") {
                // Tolerate a stray row separator between rules and rows.
                self.read_command()?;
                let _ = self.read_optional_bracket(open, "row spacing")?;
                continue;
            }
            let mut cells: Vec<Vec<Inline>> = Vec::with_capacity(ncols);
            loop {
                let cell = self.parse_inline(TextStyle::default(), InlineStop::TableCell, depth)?;
                cells.push(cell);
                if cells.len() > ncols {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        self.location(),
                        "too many alignment tabs in tabular row",
                    ));
                }
                self.skip_ws_and_comments();
                if self.peek() == Some('&') {
                    self.bump();
                    continue;
                }
                if self.starts_with("\\\\") {
                    self.read_command()?;
                    let _ = self.read_optional_bracket(open, "row spacing")?;
                    break;
                }
                if self.at_command("end") {
                    break;
                }
                if self.at_end() {
                    return Err(self.error_at(
                        LatexErrorCode::UnbalancedGroup,
                        open,
                        "missing \\end{tabular}",
                    ));
                }
                return Err(self.error(
                    LatexErrorCode::UnexpectedToken,
                    "expected '&', '\\\\' or \\end{tabular} in tabular row",
                ));
            }
            while cells.len() < ncols {
                cells.push(Vec::new());
            }
            data_rows += 1;
            if data_rows > MAX_TABLE_ROWS {
                return Err(self.error_at(
                    LatexErrorCode::LayoutLimit,
                    open,
                    format!("tabular exceeds {MAX_TABLE_ROWS} rows"),
                ));
            }
            rows.push(TableRow::Cells(cells));
        }
        if data_rows == 0 {
            return Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                open,
                "tabular contains no rows",
            ));
        }
        Ok(TableBlock {
            caption: None,
            columns,
            rows,
        })
    }

    fn expect_end_environment(
        &mut self,
        env: &str,
        open_location: (u32, u32),
    ) -> Result<(), LatexError> {
        self.skip_ws_and_comments();
        if !self.at_command("end") {
            return Err(self.error_at(
                LatexErrorCode::UnbalancedGroup,
                open_location,
                format!("missing \\end{{{env}}}"),
            ));
        }
        self.read_command()?;
        let close_location = self.location();
        let found = self.parse_env_name()?;
        if found != env {
            return Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                close_location,
                format!("expected \\end{{{env}}}, found \\end{{{found}}}"),
            ));
        }
        Ok(())
    }

    fn parse_heading(&mut self) -> Result<Block, LatexError> {
        let (name, location) = self.read_command()?;
        let base = match name.as_str() {
            "chapter" => 1,
            "section" => 1,
            "subsection" => 2,
            "subsubsection" => 3,
            "paragraph" => 4,
            _ => 5,
        };
        let level = if self.chaptered {
            match name.as_str() {
                "chapter" => 1,
                "section" => 2,
                "subsection" => 3,
                "subsubsection" => 4,
                _ => 5,
            }
        } else {
            base
        };
        let numbered = if self.peek() == Some('*') {
            self.bump();
            false
        } else {
            true
        };
        if self.peek() == Some('[') {
            self.skip_optional_bracket()?;
        }
        self.expect_open_brace()?;
        let style = TextStyle {
            bold: true,
            italic: false,
        };
        let content = self.parse_inline(style, InlineStop::Brace, 0)?;
        if content.is_empty() {
            return Err(self.error_at(
                LatexErrorCode::MissingArgument,
                location,
                "heading title is empty",
            ));
        }
        Ok(Block::Heading {
            level,
            numbered,
            content,
        })
    }

    fn parse_list(
        &mut self,
        kind: ListKind,
        env: &str,
        open_location: (u32, u32),
        depth: usize,
    ) -> Result<Block, LatexError> {
        self.enter_depth()?;
        let parsed = self.parse_list_inner(kind, env, open_location, depth);
        self.leave_depth();
        parsed
    }

    fn parse_list_inner(
        &mut self,
        kind: ListKind,
        env: &str,
        open_location: (u32, u32),
        depth: usize,
    ) -> Result<Block, LatexError> {
        let mut items: Vec<ListItem> = Vec::new();
        loop {
            self.skip_ws_and_comments();
            if self.at_command("item") {
                self.read_command()?;
                let label = self.parse_optional_item_label(depth)?;
                let blocks = self.parse_blocks(&BlockStop::ListItem, depth)?;
                items.push(ListItem { label, blocks });
                continue;
            }
            if self.at_command("end") {
                let close_location = self.location();
                self.read_command()?;
                let name = self.parse_env_name()?;
                if name != env {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        close_location,
                        format!("expected \\end{{{env}}}, found \\end{{{name}}}"),
                    ));
                }
                break;
            }
            if self.at_end() {
                return Err(self.error_at(
                    LatexErrorCode::UnbalancedGroup,
                    open_location,
                    format!("missing \\end{{{env}}}"),
                ));
            }
            return Err(self.error(
                LatexErrorCode::UnexpectedToken,
                format!("expected \\item or \\end{{{env}}}"),
            ));
        }
        if items.is_empty() {
            return Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                open_location,
                format!("{env} contains no items"),
            ));
        }
        Ok(Block::List { kind, items })
    }

    fn parse_optional_item_label(
        &mut self,
        depth: usize,
    ) -> Result<Option<Vec<Inline>>, LatexError> {
        self.skip_ws_and_comments();
        if self.peek() != Some('[') {
            return Ok(None);
        }
        self.bump();
        let label = self.parse_inline(TextStyle::default(), InlineStop::Bracket, depth)?;
        Ok(Some(label))
    }

    fn parse_inline(
        &mut self,
        base_style: TextStyle,
        stop: InlineStop,
        depth: usize,
    ) -> Result<Vec<Inline>, LatexError> {
        self.enter_depth()?;
        let mut style = base_style;
        let mut out: Vec<Inline> = Vec::new();
        let mut pending_space = false;
        let mut last_allows_space = false;

        loop {
            let (any_ws, newlines) = self.consume_text_whitespace();
            if any_ws {
                pending_space = true;
            }
            if stop == InlineStop::Paragraph && newlines >= 2 {
                break;
            }
            let Some(ch) = self.peek() else {
                if stop == InlineStop::Brace {
                    return Err(self.error(
                        LatexErrorCode::UnbalancedGroup,
                        "missing '}' before end of input",
                    ));
                }
                if stop == InlineStop::Bracket {
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "missing ']' after item label",
                    ));
                }
                break;
            };

            if stop == InlineStop::TableCell
                && (ch == '&' || self.starts_with("\\\\") || self.at_command("end"))
            {
                break;
            }
            if ch == '}' && stop == InlineStop::Brace {
                self.bump();
                break;
            }
            if ch == ']' && stop == InlineStop::Bracket {
                self.bump();
                break;
            }
            if stop == InlineStop::Paragraph && self.at_paragraph_break() {
                break;
            }
            if stop == InlineStop::ListItem && (self.at_command("item") || self.at_command("end")) {
                break;
            }
            if stop == InlineStop::BibliographyItem
                && (self.at_command("bibitem") || self.at_command("end"))
            {
                break;
            }

            match ch {
                '$' => {
                    if self.starts_with("$$") {
                        return Err(self.error(
                            LatexErrorCode::UnexpectedToken,
                            "display math '$$...$$' is not allowed inside this text",
                        ));
                    }
                    flush_space(&mut out, &mut pending_space, last_allows_space, style);
                    self.bump();
                    let nodes = self.parse_math_list(Stop::InlineDollar, depth)?;
                    self.skip_ws_and_comments();
                    if self.peek() != Some('$') || self.starts_with("$$") {
                        return Err(self.error(
                            LatexErrorCode::UnbalancedMath,
                            "expected closing '$' for inline math",
                        ));
                    }
                    self.bump();
                    out.push(Inline::Math(nodes));
                    last_allows_space = true;
                }
                '\\' => {
                    let (name, location) = self.read_command()?;
                    if name == "(" {
                        flush_space(&mut out, &mut pending_space, last_allows_space, style);
                        let nodes = self.parse_math_list(Stop::InlineParen, depth)?;
                        self.skip_ws_and_comments();
                        if !self.at_command(")") {
                            return Err(self.error_at(
                                LatexErrorCode::UnbalancedMath,
                                location,
                                "expected closing \\)",
                            ));
                        }
                        self.read_command()?;
                        out.push(Inline::Math(nodes));
                        last_allows_space = true;
                    } else {
                        self.handle_inline_command(
                            &name,
                            location,
                            &mut style,
                            depth,
                            &mut out,
                            &mut pending_space,
                            &mut last_allows_space,
                        )?;
                        if name == "par" && stop == InlineStop::Paragraph {
                            break;
                        }
                    }
                }
                '{' => {
                    flush_space(&mut out, &mut pending_space, last_allows_space, style);
                    self.bump();
                    let saved_size = self.current_text_size;
                    let group = self.parse_inline(style, InlineStop::Brace, depth)?;
                    self.current_text_size = saved_size;
                    out.extend(group);
                    last_allows_space = true;
                }
                '}' => {
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "unexpected '}' with no matching '{'",
                    ));
                }
                '~' => {
                    self.bump();
                    pending_space = true;
                }
                '&' => {
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "alignment '&' is only allowed inside math environments",
                    ));
                }
                '_' | '^' => {
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "subscripts and superscripts are only allowed in math mode",
                    ));
                }
                '#' => {
                    return Err(self.error(
                        LatexErrorCode::UnsupportedCharacter,
                        "parameter character '#' is not supported",
                    ));
                }
                _ => {
                    let run_location = self.location();
                    let mut run = String::new();
                    while let Some(next) = self.peek() {
                        if is_text_special(next) || (stop == InlineStop::Bracket && next == ']') {
                            break;
                        }
                        self.validate_text_char(next)?;
                        run.push(next);
                        self.bump();
                    }
                    if run.is_empty() {
                        return Err(self.error_at(
                            LatexErrorCode::UnsupportedCharacter,
                            run_location,
                            format!("unsupported character U+{:04X}", ch as u32),
                        ));
                    }
                    flush_space(&mut out, &mut pending_space, last_allows_space, style);
                    push_text(&mut out, &run, style);
                    last_allows_space = true;
                }
            }
        }
        self.leave_depth();
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_inline_command(
        &mut self,
        name: &str,
        location: (u32, u32),
        style: &mut TextStyle,
        depth: usize,
        out: &mut Vec<Inline>,
        pending_space: &mut bool,
        last_allows_space: &mut bool,
    ) -> Result<(), LatexError> {
        let current = *style;
        match name {
            "\\" | "newline" => {
                if name == "\\" && self.peek() == Some('*') {
                    self.bump();
                }
                if name == "\\" {
                    self.skip_optional_bracket()?;
                }
                *pending_space = false;
                out.push(Inline::LineBreak);
                *last_allows_space = false;
            }
            " " | "," | ";" | ":" | ">" => {
                *pending_space = true;
            }
            "!" | "-" | "/" => {}
            "%" | "$" | "&" | "_" | "#" | "{" | "}" => {
                let ch = name.chars().next().unwrap_or(' ');
                self.validate_text_char_at(ch, location)?;
                flush_space(out, pending_space, *last_allows_space, current);
                push_text(out, &ch.to_string(), current);
                *last_allows_space = true;
            }
            "textbackslash" => {
                flush_space(out, pending_space, *last_allows_space, current);
                push_text(out, "\\", current);
                *last_allows_space = true;
            }
            "ldots" | "dots" => {
                flush_space(out, pending_space, *last_allows_space, current);
                push_text(out, "\u{2026}", current);
                *last_allows_space = true;
            }
            "LaTeX" => {
                flush_space(out, pending_space, *last_allows_space, current);
                push_text(out, "LaTeX", current);
                *last_allows_space = true;
            }
            "TeX" => {
                flush_space(out, pending_space, *last_allows_space, current);
                push_text(out, "TeX", current);
                *last_allows_space = true;
            }
            "textbf" | "textit" | "emph" | "textnormal" | "textrm" | "textsf" | "texttt"
            | "textup" => {
                let new_style = match name {
                    "textbf" => TextStyle {
                        bold: true,
                        ..current
                    },
                    "textit" => TextStyle {
                        italic: true,
                        ..current
                    },
                    "emph" => TextStyle {
                        italic: !current.italic,
                        ..current
                    },
                    _ => TextStyle::default(),
                };
                if *pending_space && *last_allows_space {
                    // The space belongs to the surrounding text style.
                    push_text(out, " ", current);
                }
                *pending_space = false;
                self.expect_open_brace()?;
                let inner = self.parse_inline(new_style, InlineStop::Brace, depth)?;
                out.extend(inner);
                *last_allows_space = true;
            }
            "bfseries" => {
                style.bold = true;
            }
            "mdseries" => {
                style.bold = false;
            }
            "itshape" | "slshape" => {
                style.italic = true;
            }
            "upshape" => {
                style.italic = false;
            }
            "normalfont" => {
                *style = TextStyle::default();
            }
            "rmfamily" | "sffamily" | "ttfamily" | "scshape" => {}
            "tiny" | "scriptsize" | "footnotesize" | "small" | "normalsize" | "large" | "Large"
            | "LARGE" | "huge" | "Huge" => {
                let factor = match name {
                    "tiny" => 0.5,
                    "scriptsize" => 0.7,
                    "footnotesize" => 0.8,
                    "small" => 0.9,
                    "normalsize" => 1.0,
                    "large" => 1.2,
                    "Large" => 1.44,
                    "LARGE" => 1.6,
                    "huge" => 1.8,
                    _ => 2.07,
                };
                self.current_text_size = factor;
                self.paragraph_max_size = self.paragraph_max_size.max(factor);
            }
            "centering" | "raggedright" | "raggedleft" | "noindent" | "hfill" | "vfill"
            | "smallskip" | "medskip" | "bigskip" => {}
            "vspace" | "hspace" => {
                if self.peek() == Some('*') {
                    self.bump();
                }
                let _ = self.read_raw_argument(location, "space")?;
            }
            "label" => {
                let _ = self.read_raw_argument(location, "label")?;
            }
            "title" | "author" | "date" => {
                self.expect_open_brace()?;
                let value = self.parse_inline(TextStyle::default(), InlineStop::Brace, depth)?;
                match name {
                    "title" => self.title = Some(value),
                    "author" => self.author = Some(value),
                    _ => self.date = Some(value),
                }
                // Metadata commands emit no inline content.
            }
            "par" => {
                *pending_space = false;
                if !out.is_empty() {
                    // The caller breaks the paragraph for Paragraph context.
                }
            }
            "today" => {
                flush_space(out, pending_space, *last_allows_space, current);
                push_text(out, &today_text(), current);
                *last_allows_space = true;
            }
            "[" | "]" => {
                return Err(self.error_at(
                    LatexErrorCode::UnexpectedToken,
                    location,
                    "display-math delimiters are not allowed inside this text",
                ));
            }
            "begin" => {
                let env = self.parse_env_name()?;
                return Err(self.error_at(
                    LatexErrorCode::UnsupportedEnvironment,
                    location,
                    format!("environment '{env}' is not allowed inside this text"),
                ));
            }
            "end" => {
                return Err(self.error_at(
                    LatexErrorCode::UnexpectedToken,
                    location,
                    "unexpected \\end inside this text",
                ));
            }
            "item" | "chapter" | "section" | "subsection" | "subsubsection" | "paragraph"
            | "subparagraph" | "maketitle" | "tableofcontents" | "listoftables"
            | "listoffigures" | "appendix" | "newpage" | "clearpage" | "pagebreak" => {
                return Err(self.error_at(
                    LatexErrorCode::UnexpectedToken,
                    location,
                    format!("\\{name} is not allowed inside this text"),
                ));
            }
            _ => {
                return Err(self.error_at(
                    LatexErrorCode::UnsupportedCommand,
                    location,
                    format!("unsupported command \\{name}"),
                ));
            }
        }
        Ok(())
    }

    fn validate_text_char_at(&self, ch: char, location: (u32, u32)) -> Result<(), LatexError> {
        bidi::validate_text_char(self.fonts, ch).map_err(|message| {
            self.error_at(LatexErrorCode::UnsupportedCharacter, location, message)
        })
    }

    fn at_paragraph_break(&self) -> bool {
        self.starts_with("$$")
            || self.at_command("[")
            || self.starts_with("\\begin{")
            || self.at_command("chapter")
            || self.at_command("section")
            || self.at_command("subsection")
            || self.at_command("subsubsection")
            || self.at_command("paragraph")
            || self.at_command("subparagraph")
            || self.at_command("maketitle")
            || self.at_command("tableofcontents")
            || self.at_command("listoftables")
            || self.at_command("listoffigures")
            || self.at_command("appendix")
            || self.at_command("vspace")
            || self.at_command("vfill")
            || self.at_command("newpage")
            || self.at_command("clearpage")
            || self.at_command("pagebreak")
            || self.at_command("par")
            || self.at_command("item")
            || self.at_command("end")
    }

    fn parse_math_list(&mut self, stop: Stop, depth: usize) -> Result<Vec<MathNode>, LatexError> {
        self.enter_depth()?;
        let mut nodes = Vec::new();
        loop {
            self.skip_ws_and_comments();
            let Some(ch) = self.peek() else {
                return Err(self.error(
                    LatexErrorCode::UnbalancedMath,
                    format!("unterminated math: expected {}", stop.describe()),
                ));
            };

            match ch {
                '}' => {
                    if stop == Stop::Group {
                        break;
                    }
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "unexpected '}' inside math",
                    ));
                }
                '&' => {
                    if stop == Stop::Row {
                        break;
                    }
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "alignment '&' is only allowed inside matrices and align",
                    ));
                }
                '$' => {
                    if stop == Stop::InlineDollar && !self.starts_with("$$") {
                        break;
                    }
                    if stop == Stop::DisplayDollar && self.starts_with("$$") {
                        break;
                    }
                    return Err(self.error(
                        LatexErrorCode::UnexpectedToken,
                        "unexpected '$' inside math",
                    ));
                }
                ']' if stop == Stop::Bracket => break,
                '\\' => {
                    let stop_here = (self.starts_with("\\\\") && stop == Stop::Row)
                        || (self.at_command("right") && stop == Stop::Right)
                        || (self.at_command("end") && matches!(stop, Stop::Row | Stop::Equation))
                        || (self.at_command(")") && stop == Stop::InlineParen)
                        || (self.at_command("]") && stop == Stop::DisplayBracket);
                    if stop_here {
                        break;
                    }
                }
                _ => {}
            }

            let atom = self.parse_math_atom(depth)?;
            let scripted = self.parse_scripts(atom, depth)?;
            nodes.push(scripted);
        }
        self.leave_depth();
        Ok(nodes)
    }

    fn parse_math_atom(&mut self, depth: usize) -> Result<MathNode, LatexError> {
        let node = self.parse_math_atom_inner(depth)?;
        self.count_node()?;
        Ok(node)
    }

    fn parse_math_atom_inner(&mut self, depth: usize) -> Result<MathNode, LatexError> {
        let location = self.location();
        let Some(ch) = self.peek() else {
            return Err(self.error(LatexErrorCode::UnbalancedMath, "unexpected end of math"));
        };

        match ch {
            '{' => {
                self.bump();
                let body = self.parse_math_list(Stop::Group, depth)?;
                self.expect_char('}', LatexErrorCode::UnbalancedGroup)?;
                Ok(MathNode::Group(body))
            }
            '}' => Err(self.error(
                LatexErrorCode::UnexpectedToken,
                "unexpected '}' inside math",
            )),
            '^' | '_' | '\'' => {
                // Empty-base scripts such as ^2 or {}^{14}C.
                Ok(MathNode::Group(Vec::new()))
            }
            '\\' => self.parse_math_command(depth),
            'a'..='z' | 'A'..='Z' => {
                self.bump();
                Ok(MathNode::Ident(ch))
            }
            '0'..='9' => {
                self.bump();
                Ok(MathNode::Digit(ch))
            }
            '+' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch: '+',
                    class: AtomClass::Bin,
                })
            }
            '-' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch: '\u{2212}',
                    class: AtomClass::Bin,
                })
            }
            '*' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch: '\u{2217}',
                    class: AtomClass::Bin,
                })
            }
            '=' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch: '=',
                    class: AtomClass::Rel,
                })
            }
            '<' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch: '<',
                    class: AtomClass::Rel,
                })
            }
            '>' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch: '>',
                    class: AtomClass::Rel,
                })
            }
            ':' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch: ':',
                    class: AtomClass::Rel,
                })
            }
            ';' | ',' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch,
                    class: AtomClass::Punct,
                })
            }
            '(' | '[' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch,
                    class: AtomClass::Open,
                })
            }
            ')' | ']' | '!' | '?' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch,
                    class: AtomClass::Close,
                })
            }
            '|' | '/' | '.' => {
                self.bump();
                Ok(MathNode::Symbol {
                    ch,
                    class: AtomClass::Ord,
                })
            }
            '~' => {
                self.bump();
                Ok(MathNode::Space(1.0 / 3.0))
            }
            _ => {
                if bidi::is_unsupported_rtl(ch) {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCharacter,
                        location,
                        format!(
                            "right-to-left script U+{:04X} is not supported; Arabic is the only supported RTL script",
                            ch as u32
                        ),
                    ));
                }
                if bidi::is_arabic_block(ch) {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCharacter,
                        location,
                        "Arabic text in math mode must be wrapped in \\text{...}",
                    ));
                }
                if ch.is_control() {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCharacter,
                        location,
                        format!("control character U+{:04X} is not allowed", ch as u32),
                    ));
                }
                let Some(class) = direct_math_class(ch) else {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCharacter,
                        location,
                        format!("unsupported character '{ch}' in math mode"),
                    ));
                };
                if self.fonts.math_glyph(ch).is_none() {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCharacter,
                        location,
                        format!("the math font has no glyph for U+{:04X}", ch as u32),
                    ));
                }
                self.bump();
                if let Some(op) = BIG_OPS.iter().find(|entry| entry.ch == ch) {
                    Ok(MathNode::BigOp {
                        ch,
                        integral: op.integral,
                        limits: op.limits,
                    })
                } else {
                    Ok(MathNode::Symbol { ch, class })
                }
            }
        }
    }

    fn parse_math_command(&mut self, depth: usize) -> Result<MathNode, LatexError> {
        let (name, location) = self.read_command()?;
        match name.as_str() {
            "begin" => {
                let env = self.parse_env_name()?;
                let kind = match env.as_str() {
                    "matrix" => MatrixKind::Matrix,
                    "pmatrix" => MatrixKind::Pmatrix,
                    "bmatrix" => MatrixKind::Bmatrix,
                    "Bmatrix" => MatrixKind::BraceMatrix,
                    "vmatrix" => MatrixKind::Vmatrix,
                    "Vmatrix" => MatrixKind::DoubleVmatrix,
                    "cases" => MatrixKind::Cases,
                    "aligned" => MatrixKind::Aligned,
                    _ => {
                        return Err(self.error_at(
                            LatexErrorCode::UnsupportedEnvironment,
                            location,
                            format!("unsupported math environment '{env}'"),
                        ));
                    }
                };
                let rows = self.parse_env_rows(&env, depth, true)?;
                if rows.len() > MAX_MATRIX_ROWS {
                    return Err(self.error_at(
                        LatexErrorCode::LayoutLimit,
                        location,
                        format!("matrix exceeds {MAX_MATRIX_ROWS} rows"),
                    ));
                }
                Ok(MathNode::Matrix { kind, rows })
            }
            "end" => Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                location,
                "unexpected \\end inside math",
            )),
            "right" => Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                location,
                "\\right without a matching \\left",
            )),
            "left" => {
                let left = self.parse_delimiter()?;
                let body = self.parse_math_list(Stop::Right, depth)?;
                self.skip_ws_and_comments();
                if !self.at_command("right") {
                    return Err(self.error_at(
                        LatexErrorCode::UnbalancedMath,
                        location,
                        "\\left is missing a matching \\right",
                    ));
                }
                self.read_command()?;
                let right = self.parse_delimiter()?;
                Ok(MathNode::Delim { left, body, right })
            }
            "frac" | "dfrac" | "tfrac" | "binom" | "dbinom" | "tbinom" => {
                let bar = !name.ends_with("binom");
                let mode = if name.starts_with('d') {
                    FracMode::Display
                } else if name.starts_with('t') {
                    FracMode::Text
                } else {
                    FracMode::Auto
                };
                let num = self.parse_argument_list(depth)?;
                let den = self.parse_argument_list(depth)?;
                let frac = MathNode::Frac {
                    mode,
                    num,
                    den,
                    bar,
                };
                if bar {
                    Ok(frac)
                } else {
                    Ok(MathNode::Delim {
                        left: Some('('),
                        body: vec![frac],
                        right: Some(')'),
                    })
                }
            }
            "sqrt" => {
                let index = self.parse_optional_bracket_math(depth)?;
                let body = self.parse_argument_list(depth)?;
                Ok(MathNode::Sqrt { index, body })
            }
            "text" | "textrm" | "mbox" | "textnormal" | "textup" => {
                let text = self.parse_text_group(location)?;
                Ok(MathNode::Text {
                    text,
                    class: AtomClass::Ord,
                })
            }
            "operatorname" => {
                let limits = if self.peek() == Some('*') {
                    self.bump();
                    true
                } else {
                    false
                };
                let text = self.parse_text_group(location)?;
                if text.is_empty() {
                    return Err(self.error_at(
                        LatexErrorCode::MissingArgument,
                        location,
                        "\\operatorname requires a non-empty name",
                    ));
                }
                Ok(MathNode::OpName { text, limits })
            }
            "mathrm" | "mathbf" | "mathit" | "mathbb" | "mathcal" | "mathsf" | "mathtt" => {
                let alphabet = match name.as_str() {
                    "mathrm" => MathAlphabet::Upright,
                    "mathbf" => MathAlphabet::Bold,
                    "mathit" => MathAlphabet::Italic,
                    "mathbb" => MathAlphabet::DoubleStruck,
                    "mathcal" => MathAlphabet::Script,
                    "mathsf" => MathAlphabet::Sans,
                    _ => MathAlphabet::Mono,
                };
                let body = self.parse_argument_list(depth)?;
                Ok(MathNode::Alphabet { alphabet, body })
            }
            "overline" | "underline" | "widehat" | "widetilde" | "hat" | "bar" | "vec"
            | "tilde" | "dot" | "ddot" | "check" | "breve" | "acute" | "grave" => {
                let kind = match name.as_str() {
                    "overline" => AccentKind::Overline,
                    "underline" => AccentKind::Underline,
                    "widehat" => AccentKind::WideHat,
                    "widetilde" => AccentKind::WideTilde,
                    "hat" => AccentKind::Hat,
                    "bar" => AccentKind::Bar,
                    "vec" => AccentKind::Vec,
                    "tilde" => AccentKind::Tilde,
                    "dot" => AccentKind::Dot,
                    "ddot" => AccentKind::Ddot,
                    "check" => AccentKind::Check,
                    "breve" => AccentKind::Breve,
                    "acute" => AccentKind::Acute,
                    _ => AccentKind::Grave,
                };
                let body = self.parse_argument_list(depth)?;
                Ok(MathNode::Accent { kind, body })
            }
            "overset" | "stackrel" | "underset" => {
                let annotation = self.parse_argument_list(depth)?;
                let base = self.parse_argument_list(depth)?;
                let kind = if name == "underset" {
                    StackKind::Under
                } else {
                    StackKind::Over
                };
                Ok(MathNode::Stack {
                    kind,
                    annotation,
                    base,
                })
            }
            "boxed" => {
                let body = self.parse_argument_list(depth)?;
                Ok(MathNode::Boxed(body))
            }
            "displaystyle" => Ok(MathNode::StyleMark(StyleLevel::Display)),
            "textstyle" => Ok(MathNode::StyleMark(StyleLevel::Text)),
            "scriptstyle" => Ok(MathNode::StyleMark(StyleLevel::Script)),
            "scriptscriptstyle" => Ok(MathNode::StyleMark(StyleLevel::ScriptScript)),
            "limits" | "nolimits" => Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                location,
                format!("\\{name} must follow a math operator"),
            )),
            "big" | "bigl" | "bigr" | "Big" | "Bigl" | "Bigr" | "bigg" | "biggl" | "biggr"
            | "Bigg" | "Biggl" | "Biggr" => {
                let (factor, class) = match name.as_str() {
                    "big" => (1.2, AtomClass::Ord),
                    "bigl" => (1.2, AtomClass::Open),
                    "bigr" => (1.2, AtomClass::Close),
                    "Big" => (1.8, AtomClass::Ord),
                    "Bigl" => (1.8, AtomClass::Open),
                    "Bigr" => (1.8, AtomClass::Close),
                    "bigg" => (2.4, AtomClass::Ord),
                    "biggl" => (2.4, AtomClass::Open),
                    "biggr" => (2.4, AtomClass::Close),
                    "Bigg" => (3.0, AtomClass::Ord),
                    "Biggl" => (3.0, AtomClass::Open),
                    _ => (3.0, AtomClass::Close),
                };
                let delim = self.parse_delimiter()?;
                Ok(MathNode::SizedDelim {
                    delim,
                    height_factor: factor,
                    class,
                })
            }
            "\\" => Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                location,
                "line break '\\\\' is only allowed inside matrices and align",
            )),
            "{" => Ok(MathNode::Symbol {
                ch: '{',
                class: AtomClass::Open,
            }),
            "}" => Ok(MathNode::Symbol {
                ch: '}',
                class: AtomClass::Close,
            }),
            "|" => Ok(MathNode::Symbol {
                ch: '\u{2016}',
                class: AtomClass::Ord,
            }),
            "," => Ok(MathNode::Space(3.0 / 18.0)),
            ":" | ">" => Ok(MathNode::Space(4.0 / 18.0)),
            ";" => Ok(MathNode::Space(5.0 / 18.0)),
            "!" => Ok(MathNode::Space(-3.0 / 18.0)),
            " " => Ok(MathNode::Space(1.0 / 3.0)),
            "quad" => Ok(MathNode::Space(1.0)),
            "qquad" => Ok(MathNode::Space(2.0)),
            "enspace" => Ok(MathNode::Space(0.5)),
            "thinspace" => Ok(MathNode::Space(3.0 / 18.0)),
            "negthinspace" => Ok(MathNode::Space(-3.0 / 18.0)),
            "%" | "$" | "&" | "#" | "_" => {
                let escaped = name.chars().next().unwrap_or('%');
                if self.fonts.math_glyph(escaped).is_none() {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCharacter,
                        location,
                        format!("the math font has no glyph for U+{:04X}", escaped as u32),
                    ));
                }
                Ok(MathNode::Symbol {
                    ch: escaped,
                    class: AtomClass::Ord,
                })
            }
            ")" | "]" | "\\[" => Err(self.error_at(
                LatexErrorCode::UnexpectedToken,
                location,
                format!("unexpected \\{name} inside math"),
            )),
            _ => {
                if let Some(entry) = GREEK.iter().find(|entry| entry.name == name) {
                    let ch = if entry.italic {
                        italic_greek(entry.ch)
                    } else {
                        entry.ch
                    };
                    if self.fonts.math_glyph(ch).is_none() {
                        return Err(self.error_at(
                            LatexErrorCode::Font,
                            location,
                            format!("bundled math font has no glyph for \\{name}"),
                        ));
                    }
                    return Ok(MathNode::Symbol {
                        ch,
                        class: AtomClass::Ord,
                    });
                }
                if let Some(entry) = SYMBOLS.iter().find(|entry| entry.name == name) {
                    if self.fonts.math_glyph(entry.ch).is_none() {
                        return Err(self.error_at(
                            LatexErrorCode::Font,
                            location,
                            format!("bundled math font has no glyph for \\{name}"),
                        ));
                    }
                    return Ok(MathNode::Symbol {
                        ch: entry.ch,
                        class: entry.class,
                    });
                }
                if let Some(entry) = BIG_OPS.iter().find(|entry| entry.name == name) {
                    return Ok(MathNode::BigOp {
                        ch: entry.ch,
                        integral: entry.integral,
                        limits: entry.limits,
                    });
                }
                if let Some(entry) = NAMED_OPS.iter().find(|entry| entry.name == name) {
                    return Ok(MathNode::OpName {
                        text: entry.name.to_owned(),
                        limits: entry.limits,
                    });
                }
                Err(self.error_at(
                    LatexErrorCode::UnsupportedCommand,
                    location,
                    format!("unsupported command \\{name}"),
                ))
            }
        }
    }

    fn parse_optional_bracket_math(
        &mut self,
        depth: usize,
    ) -> Result<Option<Vec<MathNode>>, LatexError> {
        self.skip_ws_and_comments();
        if self.peek() != Some('[') {
            return Ok(None);
        }
        let location = self.location();
        self.bump();
        let nodes = self.parse_math_list(Stop::Bracket, depth)?;
        self.skip_ws_and_comments();
        if self.peek() != Some(']') {
            return Err(self.error_at(
                LatexErrorCode::UnbalancedMath,
                location,
                "missing ']' after root index",
            ));
        }
        self.bump();
        Ok(Some(nodes))
    }

    fn parse_argument_list(&mut self, depth: usize) -> Result<Vec<MathNode>, LatexError> {
        self.skip_ws_and_comments();
        let location = self.location();
        match self.peek() {
            Some('{') => {
                self.bump();
                let nodes = self.parse_math_list(Stop::Group, depth)?;
                self.skip_ws_and_comments();
                if self.peek() != Some('}') {
                    return Err(self.error_at(
                        LatexErrorCode::UnbalancedGroup,
                        location,
                        "missing '}' after command argument",
                    ));
                }
                self.bump();
                Ok(nodes)
            }
            Some('}') | Some('&') | Some('$') | Some(']') | None => Err(self.error_at(
                LatexErrorCode::MissingArgument,
                location,
                "missing command argument",
            )),
            Some(_) => Ok(vec![self.parse_math_atom(depth)?]),
        }
    }

    fn parse_scripts(&mut self, base: MathNode, depth: usize) -> Result<MathNode, LatexError> {
        let mut sub: Option<Vec<MathNode>> = None;
        let mut sup: Option<Vec<MathNode>> = None;
        let mut limits: Option<bool> = None;
        let mut modified = false;

        loop {
            self.skip_ws_and_comments();
            match self.peek() {
                Some('^') => {
                    let location = self.location();
                    if sup.is_some() {
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            location,
                            "double superscript",
                        ));
                    }
                    self.bump();
                    sup = Some(self.parse_argument_list(depth)?);
                    modified = true;
                }
                Some('_') => {
                    let location = self.location();
                    if sub.is_some() {
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            location,
                            "double subscript",
                        ));
                    }
                    self.bump();
                    sub = Some(self.parse_argument_list(depth)?);
                    modified = true;
                }
                Some('\'') => {
                    let location = self.location();
                    if sup.is_some() {
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            location,
                            "double superscript",
                        ));
                    }
                    let mut count = 0_usize;
                    while self.peek() == Some('\'') {
                        self.bump();
                        count = count.saturating_add(1);
                    }
                    let prime = match count {
                        0 | 1 => '\u{2032}',
                        2 => '\u{2033}',
                        _ => '\u{2034}',
                    };
                    sup = Some(vec![MathNode::Symbol {
                        ch: prime,
                        class: AtomClass::Ord,
                    }]);
                    modified = true;
                }
                Some('\\') if self.at_command("limits") => {
                    self.read_command()?;
                    limits = Some(true);
                    modified = true;
                }
                Some('\\') if self.at_command("nolimits") => {
                    self.read_command()?;
                    limits = Some(false);
                    modified = true;
                }
                _ => break,
            }
        }

        if modified {
            self.count_node()?;
            Ok(MathNode::Script {
                base: Box::new(base),
                sub,
                sup,
                limits,
            })
        } else {
            Ok(base)
        }
    }

    fn parse_delimiter(&mut self) -> Result<Option<char>, LatexError> {
        self.skip_ws_and_comments();
        let location = self.location();
        match self.peek() {
            None => Err(self.error_at(
                LatexErrorCode::MissingArgument,
                location,
                "expected a delimiter",
            )),
            Some('\\') => {
                let (name, _) = self.read_command()?;
                if let Some(delim) = delimiter_command(&name) {
                    Ok(delim)
                } else {
                    Err(self.error_at(
                        LatexErrorCode::UnsupportedCommand,
                        location,
                        format!("\\{name} is not a supported delimiter"),
                    ))
                }
            }
            Some(ch) => {
                let delim = match ch {
                    '(' => Some('('),
                    ')' => Some(')'),
                    '[' => Some('['),
                    ']' => Some(']'),
                    '|' => Some('|'),
                    '/' => Some('/'),
                    '.' => None,
                    '<' => Some('\u{27E8}'),
                    '>' => Some('\u{27E9}'),
                    _ => {
                        return Err(self.error_at(
                            LatexErrorCode::UnexpectedToken,
                            location,
                            format!("'{ch}' is not a supported delimiter"),
                        ));
                    }
                };
                self.bump();
                Ok(delim)
            }
        }
    }

    fn parse_env_rows(
        &mut self,
        env: &str,
        depth: usize,
        allow_amp: bool,
    ) -> Result<Vec<Vec<Vec<MathNode>>>, LatexError> {
        let open_location = self.location();
        let mut rows: Vec<Vec<Vec<MathNode>>> = Vec::new();
        loop {
            if rows.len() >= MAX_MATRIX_ROWS {
                return Err(self.error_at(
                    LatexErrorCode::LayoutLimit,
                    open_location,
                    format!("environment '{env}' exceeds {MAX_MATRIX_ROWS} rows"),
                ));
            }
            let mut row: Vec<Vec<MathNode>> = Vec::new();
            loop {
                if row.len() >= MAX_MATRIX_COLUMNS {
                    return Err(self.error_at(
                        LatexErrorCode::LayoutLimit,
                        open_location,
                        format!("row exceeds {MAX_MATRIX_COLUMNS} columns"),
                    ));
                }
                let cell = self.parse_math_list(Stop::Row, depth)?;
                row.push(cell);
                self.skip_ws_and_comments();
                if self.peek() == Some('&') {
                    if !allow_amp {
                        return Err(self.error(
                            LatexErrorCode::UnexpectedToken,
                            format!("alignment '&' is not allowed in {env}"),
                        ));
                    }
                    self.bump();
                    continue;
                }
                break;
            }
            rows.push(row);

            self.skip_ws_and_comments();
            if self.starts_with("\\\\") {
                self.read_command()?;
                if self.peek() == Some('*') {
                    self.bump();
                }
                self.skip_optional_bracket()?;
                continue;
            }
            if self.at_command("end") {
                let close_location = self.location();
                self.read_command()?;
                let found = self.parse_env_name()?;
                if found != env {
                    return Err(self.error_at(
                        LatexErrorCode::UnexpectedToken,
                        close_location,
                        format!("expected \\end{{{env}}}, found \\end{{{found}}}"),
                    ));
                }
                break;
            }
            return Err(self.error(
                LatexErrorCode::UnexpectedToken,
                format!("expected '&', '\\\\' or \\end{{{env}}}"),
            ));
        }

        // A trailing \\ before \end{env} produces one empty row; drop it.
        if rows.len() > 1 {
            let trailing_empty = rows
                .last()
                .is_some_and(|row| row.len() == 1 && row.first().is_some_and(Vec::is_empty));
            if trailing_empty {
                rows.pop();
            }
        }
        Ok(rows)
    }

    fn parse_text_group(&mut self, command_location: (u32, u32)) -> Result<String, LatexError> {
        self.skip_ws_and_comments();
        let open_location = self.location();
        match self.peek() {
            Some('{') => {
                self.bump();
            }
            _ => {
                return Err(self.error_at(
                    LatexErrorCode::MissingArgument,
                    command_location,
                    "expected '{' for text argument",
                ));
            }
        }

        let mut out = String::new();
        let mut pending_space = false;
        let mut brace_depth = 0_usize;
        loop {
            let location = self.location();
            let Some(ch) = self.peek() else {
                return Err(self.error_at(
                    LatexErrorCode::UnbalancedGroup,
                    open_location,
                    "missing '}' after text argument",
                ));
            };
            match ch {
                '}' => {
                    self.bump();
                    if brace_depth == 0 {
                        if pending_space && !out.is_empty() && !out.ends_with(' ') {
                            out.push(' ');
                        }
                        return Ok(out);
                    }
                    brace_depth -= 1;
                }
                '{' => {
                    brace_depth += 1;
                    self.bump();
                }
                ' ' | '\t' | '\n' => {
                    pending_space = true;
                    self.bump();
                }
                '~' => {
                    pending_space = true;
                    self.bump();
                }
                '%' => {
                    while let Some(next) = self.peek() {
                        if next == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                '$' => {
                    return Err(self.error_at(
                        LatexErrorCode::UnsupportedCharacter,
                        location,
                        "math inside \\text is not supported; close \\text first",
                    ));
                }
                '\\' => {
                    let (name, escape_location) = self.read_command()?;
                    let escaped = match name.as_str() {
                        "%" | "$" | "&" | "_" | "#" | "{" | "}" => {
                            Some(name.chars().next().unwrap_or('%'))
                        }
                        " " => {
                            pending_space = true;
                            None
                        }
                        "," | ";" | ":" | ">" => {
                            pending_space = true;
                            None
                        }
                        "!" | "-" | "/" => None,
                        "textbackslash" => Some('\\'),
                        "\\" | "newline" => {
                            pending_space = true;
                            None
                        }
                        _ => {
                            return Err(self.error_at(
                                LatexErrorCode::UnsupportedCommand,
                                escape_location,
                                format!("unsupported command \\{name} inside \\text"),
                            ));
                        }
                    };
                    if let Some(escaped) = escaped {
                        if pending_space && !out.is_empty() && !out.ends_with(' ') {
                            out.push(' ');
                        }
                        pending_space = false;
                        self.validate_text_char_at(escaped, escape_location)?;
                        out.push(escaped);
                    }
                }
                _ => {
                    if pending_space && !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    pending_space = false;
                    self.validate_text_char_at(ch, location)?;
                    out.push(ch);
                    self.bump();
                }
            }
        }
    }
}

fn flush_space(out: &mut Vec<Inline>, pending: &mut bool, allowed: bool, style: TextStyle) {
    if *pending && allowed {
        push_text(out, " ", style);
    }
    *pending = false;
}

fn push_text(out: &mut Vec<Inline>, text: &str, style: TextStyle) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text {
        text: last,
        style: last_style,
    }) = out.last_mut()
    {
        if *last_style == style {
            last.push_str(text);
            return;
        }
    }
    out.push(Inline::Text {
        text: text.to_owned(),
        style,
    });
}

fn is_text_special(ch: char) -> bool {
    matches!(
        ch,
        '$' | '%' | '\\' | '{' | '}' | '~' | '&' | '_' | '^' | '#' | ' ' | '\t' | '\n' | '\r'
    )
}

fn italic_greek(ch: char) -> char {
    let cp = ch as u32;
    if (0x03B1..=0x03C9).contains(&cp) {
        char::from_u32(0x1D6FC + (cp - 0x03B1)).unwrap_or(ch)
    } else {
        ch
    }
}

fn direct_math_class(ch: char) -> Option<AtomClass> {
    let cp = ch as u32;
    let class = match cp {
        0x00B1
        | 0x00D7
        | 0x00F7
        | 0x2212
        | 0x2213
        | 0x2216
        | 0x2218
        | 0x2219
        | 0x2217
        | 0x2229..=0x222A
        | 0x2227..=0x2228
        | 0x228E
        | 0x2293..=0x2299
        | 0x22C4
        | 0x25B3
        | 0x25B7
        | 0x25BD
        | 0x25C1 => AtomClass::Bin,
        0x2190..=0x21D5
        | 0x2234..=0x2235
        | 0x2243
        | 0x2245
        | 0x2248
        | 0x224D
        | 0x2260..=0x2261
        | 0x2264..=0x226B
        | 0x2272..=0x2273
        | 0x227A..=0x227B
        | 0x2282..=0x2287
        | 0x228A..=0x228B
        | 0x228F..=0x2292
        | 0x22A2..=0x22A5
        | 0x22A8
        | 0x2223..=0x2226
        | 0x2250
        | 0x225C
        | 0x27F5..=0x27FA
        | 0x27FC
        | 0x2A7D
        | 0x2A7E
        | 0x2AAF
        | 0x2AB0 => AtomClass::Rel,
        0x27E8 | 0x2308 | 0x230A => AtomClass::Open,
        0x27E9 | 0x2309 | 0x230B => AtomClass::Close,
        0x002C | 0x003B => AtomClass::Punct,
        0x2211 | 0x220F | 0x2210 | 0x222B..=0x222E | 0x22C0..=0x22C3 | 0x2A00..=0x2A06 => {
            AtomClass::Op
        }
        _ => {
            // Printable non-ASCII characters are accepted when the math font has them.
            if cp < 0x20 || cp == 0x7F {
                return None;
            }
            if ch.is_ascii() {
                return None;
            }
            AtomClass::Ord
        }
    };
    Some(class)
}

fn delimiter_command(name: &str) -> Option<Option<char>> {
    let delim = match name {
        "{" | "lbrace" => Some('{'),
        "}" | "rbrace" => Some('}'),
        "|" | "Vert" | "lVert" | "rVert" => Some('\u{2016}'),
        "vert" | "lvert" | "rvert" => Some('|'),
        "langle" => Some('\u{27E8}'),
        "rangle" => Some('\u{27E9}'),
        "lfloor" => Some('\u{230A}'),
        "rfloor" => Some('\u{230B}'),
        "lceil" => Some('\u{2308}'),
        "rceil" => Some('\u{2309}'),
        "backslash" => Some('\\'),
        "lbrack" => Some('['),
        "rbrack" => Some(']'),
        "slash" => Some('/'),
        "uparrow" => Some('\u{2191}'),
        "downarrow" => Some('\u{2193}'),
        "updownarrow" => Some('\u{2195}'),
        "Uparrow" => Some('\u{21D1}'),
        "Downarrow" => Some('\u{21D3}'),
        "Updownarrow" => Some('\u{21D5}'),
        _ => return None,
    };
    Some(delim)
}

fn parse_length(text: &str, em_size: f32) -> Option<f32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let split = text
        .char_indices()
        .find(|(index, ch)| {
            !(ch.is_ascii_digit() || *ch == '.' || ((*ch == '+' || *ch == '-') && *index == 0))
        })
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let value: f32 = number.parse().ok()?;
    let factor = match unit.trim() {
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "in" => 72.0,
        "pt" => 1.0,
        "em" => em_size,
        "ex" => em_size * 0.5,
        _ => return None,
    };
    let points = value * factor;
    (points.is_finite() && points >= 0.0).then_some(points)
}

pub(crate) fn today_text() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| (duration.as_secs() / 86_400) as i64)
        .unwrap_or(0);
    let (year, month, day) = civil_from_days(days);
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let name = MONTHS
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("January");
    format!("{name} {day}, {year}")
}

/// Converts days since 1970-01-01 to a proleptic Gregorian (year, month, day).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}
