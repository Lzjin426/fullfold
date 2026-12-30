//! 受限 HTML 解析器（Node/Child 与标签扫描），由 native_html.rs 复用。

#[derive(Debug, Clone)]
pub(super) struct Node {
    pub(super) name: String,
    pub(super) attrs: Vec<(String, String)>,
    pub(super) children: Vec<Child>,
}

#[derive(Debug, Clone)]
pub(super) enum Child {
    Node(Node),
    Text(String),
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(end) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let name = &rest[1..end];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some('\u{00A0}'),
            _ if name.starts_with("#x") || name.starts_with("#X") => {
                u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32)
            }
            _ if name.starts_with('#') => name[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn parse_attrs(raw: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        if i <= start {
            i += 1;
            continue;
        }
        let name = raw[start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            attrs.push((name, String::new()));
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            attrs.push((name, String::new()));
            break;
        }
        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            let vstart = i;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            let v = decode_entities(&raw[vstart..i]);
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let vstart = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            decode_entities(&raw[vstart..i])
        };
        attrs.push((name, value));
    }
    attrs
}

fn is_void_tag(name: &str) -> bool {
    matches!(
        name,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta"
            | "param" | "source" | "track" | "wbr"
    )
}

pub(super) fn parse_html(html: &str) -> Node {
    let mut root = Node {
        name: String::new(),
        attrs: Vec::new(),
        children: Vec::new(),
    };
    let mut stack: Vec<Node> = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            let text = decode_entities(rest);
            if !text.is_empty() {
                push_child(&mut root, &mut stack, Child::Text(text));
            }
            break;
        };
        if lt > 0 {
            let text = decode_entities(&rest[..lt]);
            if !text.is_empty() {
                push_child(&mut root, &mut stack, Child::Text(text));
            }
            rest = &rest[lt..];
        }
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                rest = &rest[end + 3..];
            } else {
                break;
            }
            continue;
        }
        let Some(gt) = rest.find('>') else {
            let text = decode_entities(rest);
            push_child(&mut root, &mut stack, Child::Text(text));
            break;
        };
        let tag = &rest[1..gt];
        rest = &rest[gt + 1..];
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(closing) = trimmed.strip_prefix('/') {
            let name = closing
                .trim()
                .split(|c: char| c.is_whitespace())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(pos) = stack.iter().rposition(|n| n.name == name) {
                while stack.len() > pos {
                    let node = stack.pop().expect("stack len checked");
                    push_child(&mut root, &mut stack, Child::Node(node));
                }
            }
            continue;
        }
        let name_end = trimmed
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(trimmed.len());
        let name = trimmed[..name_end].to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let attrs_raw = if name_end < trimmed.len() {
            trimmed[name_end..].trim_start_matches('/').trim()
        } else {
            ""
        };
        let attrs = parse_attrs(attrs_raw);
        let self_closing = trimmed.ends_with('/') || is_void_tag(&name);
        let node = Node {
            name,
            attrs,
            children: Vec::new(),
        };
        if self_closing {
            push_child(&mut root, &mut stack, Child::Node(node));
        } else {
            stack.push(node);
        }
    }
    while let Some(node) = stack.pop() {
        push_child(&mut root, &mut stack, Child::Node(node));
    }
    root
}

fn push_child(root: &mut Node, stack: &mut [Node], child: Child) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(child);
    } else {
        root.children.push(child);
    }
}
