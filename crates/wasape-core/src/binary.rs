//! Binary node codec: the compact XML-like encoding carried inside Noise
//! transport frames.
//!
//! A node has a tag, attributes and optional content (child nodes or bytes).
//! Strings are written as dictionary tokens when possible, as packed
//! nibble/hex strings when they fit those alphabets, as JIDs when they parse as
//! one, and otherwise as length-prefixed bytes. The layout is documented in
//! `specs/02-binary-nodes.md`.
//!
//! The decoder is defensive: bounded recursion, no allocation beyond the input
//! size, and errors instead of panics on any malformed input.

use std::fmt;
use std::io::Read;

use wasape_proto::{double_byte, single_byte, token_for, Token};

use crate::jid::{domain_type_of, server_of_domain_type, Jid, SERVER_INTEROP, SERVER_MSGR};
use crate::Error;

/// Tag bytes.
pub mod tag {
    pub const LIST_EMPTY: u8 = 0;
    pub const DICTIONARY_0: u8 = 236;
    pub const DICTIONARY_3: u8 = 239;
    pub const INTEROP_JID: u8 = 245;
    pub const FB_JID: u8 = 246;
    pub const AD_JID: u8 = 247;
    pub const LIST_8: u8 = 248;
    pub const LIST_16: u8 = 249;
    pub const JID_PAIR: u8 = 250;
    pub const HEX_8: u8 = 251;
    pub const BINARY_8: u8 = 252;
    pub const BINARY_20: u8 = 253;
    pub const BINARY_32: u8 = 254;
    pub const NIBBLE_8: u8 = 255;
}

/// Frame flag: the node bytes are zlib-compressed.
pub const FLAG_COMPRESSED: u8 = 0x02;

const MAX_DEPTH: usize = 64;
const MAX_INFLATED: u64 = 16 * 1024 * 1024;
const NIBBLE_ALPHABET: &[u8; 12] = b"0123456789-.";
const HEX_ALPHABET: &[u8; 16] = b"0123456789ABCDEF";
const MAX_PACKED_CHARS: usize = 127 * 2;

/// Node content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Content {
    #[default]
    None,
    Nodes(Vec<Node>),
    Bytes(Vec<u8>),
}

/// A protocol node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub tag: String,
    /// Attributes in wire order. JID values are kept in their string form.
    pub attrs: Vec<(String, String)>,
    pub content: Content,
}

impl Node {
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            attrs: Vec::new(),
            content: Content::None,
        }
    }

    /// Adds an attribute (builder style).
    pub fn attr(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.attrs.push((key.into(), value.into()));
        self
    }

    /// Sets child nodes (builder style).
    pub fn children(mut self, nodes: Vec<Node>) -> Self {
        self.content = Content::Nodes(nodes);
        self
    }

    /// Sets byte content (builder style).
    pub fn bytes(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.content = Content::Bytes(bytes.into());
        self
    }

    /// The value of attribute `key`.
    pub fn get_attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Child nodes, or an empty slice.
    pub fn child_nodes(&self) -> &[Node] {
        match &self.content {
            Content::Nodes(n) => n,
            _ => &[],
        }
    }

    /// The first child with tag `tag`.
    pub fn child(&self, tag: &str) -> Option<&Node> {
        self.child_nodes().iter().find(|n| n.tag == tag)
    }

    /// Byte content, if any.
    pub fn content_bytes(&self) -> Option<&[u8]> {
        match &self.content {
            Content::Bytes(b) => Some(b),
            _ => None,
        }
    }
}

impl fmt::Display for Node {
    /// XML-like rendering for logs. Byte content is shown as its length.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{}", self.tag)?;
        for (k, v) in &self.attrs {
            write!(f, " {k}=\"{v}\"")?;
        }
        match &self.content {
            Content::None => f.write_str("/>"),
            Content::Bytes(b) => match std::str::from_utf8(b) {
                Ok(s) if s.len() <= 64 && !s.contains('<') => write!(f, ">{s}</{}>", self.tag),
                _ => write!(f, "><!-- {} bytes --></{}>", b.len(), self.tag),
            },
            Content::Nodes(nodes) => {
                f.write_str(">")?;
                for n in nodes {
                    write!(f, "{n}")?;
                }
                write!(f, "</{}>", self.tag)
            }
        }
    }
}

// ---------------------------------------------------------------- encoding

/// Encodes a node to bytes (without the frame flag byte).
pub fn encode(node: &Node) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    write_node(&mut out, node, 0)?;
    Ok(out)
}

/// Encodes a node as a frame payload: a flags byte (uncompressed) followed by
/// the node.
pub fn encode_frame(node: &Node) -> Result<Vec<u8>, Error> {
    let mut out = vec![0u8];
    write_node(&mut out, node, 0)?;
    Ok(out)
}

fn write_list_start(out: &mut Vec<u8>, size: usize) -> Result<(), Error> {
    match size {
        0 => out.push(tag::LIST_EMPTY),
        1..=0xFF => {
            out.push(tag::LIST_8);
            out.push(size as u8);
        }
        0x100..=0xFFFF => {
            out.push(tag::LIST_16);
            out.extend_from_slice(&(size as u16).to_be_bytes());
        }
        _ => return Err(Error::TooLarge),
    }
    Ok(())
}

fn write_node(out: &mut Vec<u8>, node: &Node, depth: usize) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(Error::TooDeep);
    }
    if node.tag.is_empty() {
        return Err(Error::EmptyNode);
    }
    let has_content = !matches!(node.content, Content::None);
    let size = 1 + 2 * node.attrs.len() + usize::from(has_content);
    write_list_start(out, size)?;
    write_string(out, &node.tag)?;
    for (k, v) in &node.attrs {
        write_string(out, k)?;
        write_string(out, v)?;
    }
    match &node.content {
        Content::None => {}
        Content::Bytes(b) => write_bytes(out, b)?,
        Content::Nodes(nodes) => {
            write_list_start(out, nodes.len())?;
            for n in nodes {
                write_node(out, n, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn write_bytes(out: &mut Vec<u8>, b: &[u8]) -> Result<(), Error> {
    let len = b.len();
    if len < 0x100 {
        out.push(tag::BINARY_8);
        out.push(len as u8);
    } else if len < 0x10_0000 {
        out.push(tag::BINARY_20);
        out.extend_from_slice(&[((len >> 16) & 0x0F) as u8, (len >> 8) as u8, len as u8]);
    } else if let Ok(l) = u32::try_from(len) {
        out.push(tag::BINARY_32);
        out.extend_from_slice(&l.to_be_bytes());
    } else {
        return Err(Error::TooLarge);
    }
    out.extend_from_slice(b);
    Ok(())
}

fn write_string(out: &mut Vec<u8>, s: &str) -> Result<(), Error> {
    if let Some(t) = token_for(s) {
        match t {
            Token::Single(b) => out.push(b),
            Token::Double { dict, index } => {
                out.push(tag::DICTIONARY_0 + dict);
                out.push(index);
            }
        }
        return Ok(());
    }
    if s.contains('@') {
        if let Ok(jid) = s.parse::<Jid>() {
            // Only use the JID encoding if it reproduces the same string.
            if jid.to_string() == s {
                return write_jid(out, &jid);
            }
        }
    }
    if let Some(t) = packable(s) {
        return write_packed(out, s, t);
    }
    write_bytes(out, s.as_bytes())
}

fn write_jid(out: &mut Vec<u8>, jid: &Jid) -> Result<(), Error> {
    let has_device = jid.device != 0 || jid.agent != 0;
    if jid.server == SERVER_INTEROP {
        out.push(tag::INTEROP_JID);
        write_string(out, &jid.user)?;
        out.extend_from_slice(&jid.device.to_be_bytes());
        out.extend_from_slice(&jid.integrator.to_be_bytes());
        return write_string(out, &jid.server);
    }
    if jid.server == SERVER_MSGR && has_device {
        out.push(tag::FB_JID);
        write_string(out, &jid.user)?;
        out.extend_from_slice(&jid.device.to_be_bytes());
        return write_string(out, &jid.server);
    }
    if let (true, Some(domain), Ok(device), 0) = (
        has_device,
        domain_type_of(&jid.server),
        u8::try_from(jid.device),
        jid.agent,
    ) {
        out.push(tag::AD_JID);
        out.push(domain);
        out.push(device);
        return write_string(out, &jid.user);
    }
    if has_device {
        // No compact form for this combination: send it as plain bytes.
        return write_bytes(out, jid.to_string().as_bytes());
    }
    out.push(tag::JID_PAIR);
    if jid.user.is_empty() {
        out.push(tag::LIST_EMPTY);
    } else {
        write_string(out, &jid.user)?;
    }
    write_string(out, &jid.server)
}

#[derive(Clone, Copy)]
enum Packed {
    Nibble,
    Hex,
}

fn packable(s: &str) -> Option<Packed> {
    if s.is_empty() || s.len() > MAX_PACKED_CHARS {
        return None;
    }
    let b = s.as_bytes();
    if b.iter().all(|c| NIBBLE_ALPHABET.contains(c)) {
        Some(Packed::Nibble)
    } else if b.iter().all(|c| HEX_ALPHABET.contains(c)) {
        Some(Packed::Hex)
    } else {
        None
    }
}

fn nibble_value(kind: Packed, c: u8) -> u8 {
    let alphabet: &[u8] = match kind {
        Packed::Nibble => NIBBLE_ALPHABET,
        Packed::Hex => HEX_ALPHABET,
    };
    // Callers checked membership in `packable`.
    alphabet.iter().position(|&a| a == c).unwrap_or(0) as u8
}

fn write_packed(out: &mut Vec<u8>, s: &str, kind: Packed) -> Result<(), Error> {
    out.push(match kind {
        Packed::Nibble => tag::NIBBLE_8,
        Packed::Hex => tag::HEX_8,
    });
    let b = s.as_bytes();
    let odd = b.len() % 2 == 1;
    let n_bytes = b.len().div_ceil(2);
    let n = u8::try_from(n_bytes).map_err(|_| Error::TooLarge)?;
    out.push(if odd { 0x80 | n } else { n });
    for pair in b.chunks(2) {
        let hi = nibble_value(kind, pair[0]);
        let lo = pair.get(1).map_or(0x0F, |&c| nibble_value(kind, c));
        out.push((hi << 4) | lo);
    }
    Ok(())
}

// ---------------------------------------------------------------- decoding

/// Decodes a frame payload: flags byte, then a (possibly compressed) node.
pub fn decode_frame(payload: &[u8]) -> Result<Node, Error> {
    let (&flags, rest) = payload.split_first().ok_or(Error::Truncated)?;
    if flags & FLAG_COMPRESSED != 0 {
        let mut inflated = Vec::new();
        flate2::read::ZlibDecoder::new(rest)
            .take(MAX_INFLATED + 1)
            .read_to_end(&mut inflated)
            .map_err(|_| Error::Decompress)?;
        if inflated.len() as u64 > MAX_INFLATED {
            return Err(Error::TooLarge);
        }
        decode(&inflated)
    } else {
        decode(rest)
    }
}

/// Decodes one node that must span all of `bytes`.
pub fn decode(bytes: &[u8]) -> Result<Node, Error> {
    let mut r = Reader { buf: bytes, pos: 0 };
    let node = r.read_node(0)?;
    if r.pos != bytes.len() {
        return Err(Error::TrailingBytes);
    }
    Ok(node)
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::Truncated)?;
        let s = self.buf.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn list_size(&mut self, t: u8) -> Result<usize, Error> {
        match t {
            tag::LIST_EMPTY => Ok(0),
            tag::LIST_8 => Ok(usize::from(self.u8()?)),
            tag::LIST_16 => Ok(usize::from(self.u16()?)),
            other => Err(Error::InvalidTag(other)),
        }
    }

    fn read_node(&mut self, depth: usize) -> Result<Node, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        let t = self.u8()?;
        let size = self.list_size(t)?;
        if size == 0 {
            return Err(Error::EmptyNode);
        }
        let tag = self.read_string_tag()?;
        if tag.is_empty() {
            return Err(Error::EmptyNode);
        }
        let n_attrs = (size - 1) / 2;
        let mut attrs = Vec::with_capacity(n_attrs.min(self.buf.len() - self.pos));
        for _ in 0..n_attrs {
            let k = self.read_string_tag()?;
            let v = self.read_string_tag()?;
            attrs.push((k, v));
        }
        let content = if size % 2 == 0 {
            self.read_content(depth)?
        } else {
            Content::None
        };
        Ok(Node {
            tag,
            attrs,
            content,
        })
    }

    fn read_content(&mut self, depth: usize) -> Result<Content, Error> {
        let t = self.u8()?;
        match t {
            tag::LIST_EMPTY | tag::LIST_8 | tag::LIST_16 => {
                let n = self.list_size(t)?;
                // Each child needs at least two bytes.
                let mut nodes = Vec::with_capacity(n.min((self.buf.len() - self.pos) / 2));
                for _ in 0..n {
                    nodes.push(self.read_node(depth + 1)?);
                }
                Ok(Content::Nodes(nodes))
            }
            tag::BINARY_8 | tag::BINARY_20 | tag::BINARY_32 => {
                Ok(Content::Bytes(self.read_binary(t)?.to_vec()))
            }
            _ => Ok(Content::Bytes(self.read_string(t)?.into_bytes())),
        }
    }

    fn read_binary(&mut self, t: u8) -> Result<&'a [u8], Error> {
        let len = match t {
            tag::BINARY_8 => usize::from(self.u8()?),
            tag::BINARY_20 => {
                let b = self.take(3)?;
                (usize::from(b[0] & 0x0F) << 16) | (usize::from(b[1]) << 8) | usize::from(b[2])
            }
            tag::BINARY_32 => {
                let b = self.take(4)?;
                usize::try_from(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
                    .map_err(|_| Error::TooLarge)?
            }
            other => return Err(Error::InvalidTag(other)),
        };
        self.take(len)
    }

    fn read_string_tag(&mut self) -> Result<String, Error> {
        let t = self.u8()?;
        self.read_string(t)
    }

    fn read_string(&mut self, t: u8) -> Result<String, Error> {
        match t {
            tag::LIST_EMPTY => Ok(String::new()),
            1..=235 => single_byte(t).map(str::to_owned).ok_or(Error::InvalidToken),
            tag::DICTIONARY_0..=tag::DICTIONARY_3 => {
                let index = self.u8()?;
                double_byte(t - tag::DICTIONARY_0, index)
                    .map(str::to_owned)
                    .ok_or(Error::InvalidToken)
            }
            tag::BINARY_8 | tag::BINARY_20 | tag::BINARY_32 => {
                let b = self.read_binary(t)?;
                String::from_utf8(b.to_vec()).map_err(|_| Error::InvalidUtf8)
            }
            tag::NIBBLE_8 => self.read_packed(Packed::Nibble),
            tag::HEX_8 => self.read_packed(Packed::Hex),
            tag::JID_PAIR => {
                let user = self.read_string_tag()?;
                let server = self.read_string_tag()?;
                if server.is_empty() {
                    return Err(Error::InvalidJid);
                }
                Ok(Jid::new(user, server).to_string())
            }
            tag::AD_JID => {
                let domain = self.u8()?;
                let device = self.u8()?;
                let user = self.read_string_tag()?;
                let server = server_of_domain_type(domain).ok_or(Error::InvalidJid)?;
                Ok(Jid::new(user, server)
                    .with_device(u16::from(device))
                    .to_string())
            }
            tag::FB_JID => {
                let user = self.read_string_tag()?;
                let device = self.u16()?;
                let server = self.read_string_tag()?;
                Ok(Jid::new(user, server).with_device(device).to_string())
            }
            tag::INTEROP_JID => {
                let user = self.read_string_tag()?;
                let device = self.u16()?;
                let integrator = self.u16()?;
                let server = self.read_string_tag()?;
                let mut jid = Jid::new(user, server).with_device(device);
                jid.integrator = integrator;
                Ok(jid.to_string())
            }
            other => Err(Error::InvalidTag(other)),
        }
    }

    fn read_packed(&mut self, kind: Packed) -> Result<String, Error> {
        let start = self.u8()?;
        let n = usize::from(start & 0x7F);
        let odd = start & 0x80 != 0;
        let bytes = self.take(n)?;
        let alphabet: &[u8] = match kind {
            Packed::Nibble => NIBBLE_ALPHABET,
            Packed::Hex => HEX_ALPHABET,
        };
        let mut s = String::with_capacity(n * 2);
        for (i, &b) in bytes.iter().enumerate() {
            let last = i + 1 == n;
            for (j, nib) in [b >> 4, b & 0x0F].into_iter().enumerate() {
                if odd && last && j == 1 {
                    break;
                }
                let c = alphabet.get(usize::from(nib)).ok_or(Error::InvalidToken)?;
                s.push(char::from(*c));
            }
        }
        Ok(s)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn roundtrip(node: &Node) -> Node {
        decode(&encode(node).unwrap()).unwrap()
    }

    #[test]
    fn simple_node() {
        let n = Node::new("iq")
            .attr("id", "1A2B")
            .attr("type", "get")
            .attr("to", "s.whatsapp.net")
            .attr("xmlns", "w:p")
            .children(vec![Node::new("ping")]);
        assert_eq!(roundtrip(&n), n);
    }

    #[test]
    fn tokens_are_one_byte() {
        let bytes = encode(&Node::new("receipt")).unwrap();
        assert_eq!(bytes.len(), 3); // LIST_8, size, token
        assert_eq!(bytes[0], tag::LIST_8);
    }

    #[test]
    fn jids_use_compact_forms() {
        for (jid, first_tag) in [
            ("573001234567@s.whatsapp.net", tag::JID_PAIR),
            ("573001234567:12@s.whatsapp.net", tag::AD_JID),
            ("123456789012345:3@lid", tag::AD_JID),
            ("120363000000000000@g.us", tag::JID_PAIR),
        ] {
            let mut out = Vec::new();
            write_string(&mut out, jid).unwrap();
            assert_eq!(out[0], first_tag, "{jid}");
            let n = Node::new("message").attr("to", jid);
            assert_eq!(roundtrip(&n), n);
        }
    }

    #[test]
    fn packed_strings() {
        for s in [
            "0",
            "12",
            "573001234567",
            "1.2-3",
            "ABCDEF0123",
            "F",
            "3EB0C2A1",
        ] {
            assert!(packable(s).is_some(), "{s}");
            let n = Node::new("x").attr("id", s);
            assert_eq!(roundtrip(&n), n, "{s}");
        }
        let long = "1".repeat(MAX_PACKED_CHARS + 1);
        assert!(packable(&long).is_none());
        let n = Node::new("x").attr("id", long);
        assert_eq!(roundtrip(&n), n);
    }

    #[test]
    fn byte_content_sizes() {
        for len in [0, 1, 255, 256, 0x10_0000 - 1, 0x10_0000] {
            let n = Node::new("enc").bytes(vec![0xAB; len]);
            assert_eq!(roundtrip(&n), n, "len {len}");
        }
    }

    #[test]
    fn many_children_use_list16() {
        let n = Node::new("list").children((0..300).map(|_| Node::new("item")).collect());
        assert_eq!(roundtrip(&n), n);
    }

    #[test]
    fn frame_with_and_without_compression() {
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;

        let n = Node::new("success").attr("t", "1766000000");
        let plain = encode_frame(&n).unwrap();
        assert_eq!(decode_frame(&plain).unwrap(), n);

        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(&encode(&n).unwrap()).unwrap();
        let mut compressed = vec![FLAG_COMPRESSED];
        compressed.extend(z.finish().unwrap());
        assert_eq!(decode_frame(&compressed).unwrap(), n);
    }

    #[test]
    fn malformed_inputs_are_errors() {
        assert_eq!(decode(&[]), Err(Error::Truncated));
        assert_eq!(decode(&[tag::LIST_EMPTY]), Err(Error::EmptyNode));
        assert_eq!(decode(&[tag::LIST_8, 1]), Err(Error::Truncated));
        assert_eq!(decode(&[tag::LIST_8, 1, 240]), Err(Error::InvalidTag(240)));
        assert_eq!(
            decode(&[tag::LIST_8, 1, tag::BINARY_32, 0xFF, 0xFF, 0xFF, 0xFF]),
            Err(Error::Truncated)
        );
        assert_eq!(decode(&[tag::LIST_8, 1, 3, 0]), Err(Error::TrailingBytes));
        assert_eq!(
            decode_frame(&[FLAG_COMPRESSED, 1, 2, 3]),
            Err(Error::Decompress)
        );
    }

    #[test]
    fn deep_nesting_is_rejected() {
        let mut bytes = Vec::new();
        for _ in 0..(MAX_DEPTH + 2) {
            bytes.extend_from_slice(&[tag::LIST_8, 2, 3, tag::LIST_8, 1]);
        }
        assert_eq!(decode(&bytes), Err(Error::TooDeep));
    }

    #[test]
    fn display_is_readable() {
        let n = Node::new("iq")
            .attr("type", "get")
            .children(vec![Node::new("ping")]);
        assert_eq!(n.to_string(), r#"<iq type="get"><ping/></iq>"#);
    }

    fn arb_string() -> impl Strategy<Value = String> {
        prop_oneof![
            "[a-z]{1,12}",
            "[0-9]{1,40}",
            "[0-9A-F]{1,40}",
            "[0-9]{5,15}(:[1-9][0-9]?)?@(s\\.whatsapp\\.net|lid)",
            "[0-9]{10,18}@(g\\.us|newsletter)",
            ".{0,40}",
            proptest::sample::select(wasape_proto::SINGLE_BYTE.to_vec()).prop_map(str::to_owned),
        ]
    }

    fn arb_node() -> impl Strategy<Value = Node> {
        let leaf = (
            arb_string().prop_filter("tag", |s| !s.is_empty()),
            proptest::collection::vec((arb_string(), arb_string()), 0..4),
            proptest::option::of(proptest::collection::vec(any::<u8>(), 0..64)),
        )
            .prop_map(|(tag, attrs, bytes)| Node {
                tag,
                attrs,
                content: bytes.map_or(Content::None, Content::Bytes),
            });
        leaf.prop_recursive(4, 32, 6, |inner| {
            (
                arb_string().prop_filter("tag", |s| !s.is_empty()),
                proptest::collection::vec((arb_string(), arb_string()), 0..3),
                proptest::collection::vec(inner, 0..6),
            )
                .prop_map(|(tag, attrs, kids)| Node {
                    tag,
                    attrs,
                    content: Content::Nodes(kids),
                })
        })
    }

    proptest! {
        #[test]
        fn prop_roundtrip(node in arb_node()) {
            let bytes = encode(&node).unwrap();
            prop_assert_eq!(decode(&bytes).unwrap(), node);
        }

        #[test]
        fn prop_decoder_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&bytes);
            let _ = decode_frame(&bytes);
        }
    }
}
