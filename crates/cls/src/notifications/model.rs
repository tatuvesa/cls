//! A notification as parsed from a D-Bus `Notify` call, plus the rules for timeouts and the
//! body markup. No widgets here, so all of it is unit-tested.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use gtk4::glib;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// Pixels from the `image-data` hint, already shrunk and converted to tightly packed RGBA.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: u32,
    pub app_name: String,
    /// Icon name, file path or `file://` URI.
    pub app_icon: String,
    pub desktop_entry: String,
    /// Plain text.
    pub summary: String,
    /// Pango markup, already cleaned by [`sanitize_markup`].
    pub body: String,
    /// Buttons, without the default action: (key, label).
    pub actions: Vec<(String, String)>,
    pub default_action: bool,
    pub urgency: Urgency,
    pub category: String,
    pub image_path: String,
    #[serde(skip)]
    pub image: Option<Image>,
    /// 0–100 from the `value` hint.
    pub progress: Option<i32>,
    /// Not kept in the history.
    #[serde(skip)]
    pub transient: bool,
    /// Stays after an action is invoked.
    pub resident: bool,
    /// Notifications with the same app and tag replace each other (volume OSDs and the like).
    pub stack_tag: String,
    /// What the app asked for: -1 server default, 0 never, otherwise milliseconds.
    pub expire_timeout: i32,
    /// Unix time in seconds.
    pub time: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Largest side of a stored image. Bigger pictures cost memory for no visible gain.
const IMAGE_MAX: u32 = 128;

impl Note {
    /// Build from the `Notify` arguments; `id` is assigned by the caller.
    #[allow(clippy::too_many_arguments)]
    pub fn from_call(
        app_name: String,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: &HashMap<String, glib::Variant>,
        expire_timeout: i32,
    ) -> Note {
        let str_hint = |keys: &[&str]| {
            keys.iter().find_map(|k| hints.get(*k).and_then(|v| v.get::<String>())).unwrap_or_default()
        };
        let urgency = match hints.get("urgency").and_then(|v| v.get::<u8>().or_else(|| v.get::<u32>().map(|u| u as u8))) {
            Some(0) => Urgency::Low,
            Some(2) => Urgency::Critical,
            _ => Urgency::Normal,
        };
        let mut pairs = Vec::new();
        let mut default_action = false;
        for pair in actions.chunks(2) {
            let [key, label] = pair else { continue };
            if key == "default" {
                default_action = true;
            } else {
                pairs.push((key.clone(), label.clone()));
            }
        }
        let image = ["image-data", "image_data", "icon_data"]
            .iter()
            .find_map(|k| hints.get(*k))
            .and_then(|v| v.get::<(i32, i32, i32, bool, i32, i32, Vec<u8>)>())
            .and_then(|(w, h, stride, alpha, bits, channels, data)| raw_image(w, h, stride, alpha, bits, channels, &data));
        Note {
            id: 0,
            app_name,
            app_icon,
            desktop_entry: str_hint(&["desktop-entry"]),
            summary,
            body: sanitize_markup(&body),
            actions: pairs,
            default_action,
            urgency,
            category: str_hint(&["category"]),
            image_path: str_hint(&["image-path", "image_path"]),
            image,
            progress: hints.get("value").and_then(|v| v.get::<i32>().or_else(|| v.get::<u32>().map(|u| u as i32))).map(|p| p.clamp(0, 100)),
            transient: hints.get("transient").and_then(|v| v.get::<bool>()).unwrap_or(false),
            resident: hints.get("resident").and_then(|v| v.get::<bool>()).unwrap_or(false),
            stack_tag: str_hint(&["x-canonical-private-synchronous", "x-dunst-stack-tag"]),
            expire_timeout,
            time: now(),
        }
    }

    /// How long the popup stays, or None to keep it until dismissed.
    pub fn timeout_ms(&self, c: &cls_config::Notifications) -> Option<u32> {
        let default = match self.urgency {
            Urgency::Low => c.timeout_low,
            Urgency::Normal => c.timeout_normal,
            Urgency::Critical => c.timeout_critical,
        };
        let ms = match self.expire_timeout {
            _ if c.ignore_app_timeout => default,
            t if t < 0 => default,
            0 => 0,
            t => t as u32,
        };
        (ms > 0).then_some(ms)
    }

    /// Same app and text, for suppressing duplicates.
    pub fn same_content(&self, other: &Note) -> bool {
        self.app_name == other.app_name && self.summary == other.summary && self.body == other.body
    }

    /// "now", "5 min", "3 h", or "2 d" since the notification arrived.
    pub fn age(&self, now: u64) -> String {
        let s = now.saturating_sub(self.time);
        match s {
            0..60 => "now".into(),
            60..3600 => format!("{} min", s / 60),
            3600..86_400 => format!("{} h", s / 3600),
            _ => format!("{} d", s / 86_400),
        }
    }
}

/// Convert `image-data` (8 bits per sample, RGB or RGBA rows with padding) into packed
/// RGBA no larger than [`IMAGE_MAX`], averaging the pixels each output pixel covers.
fn raw_image(w: i32, h: i32, stride: i32, alpha: bool, bits: i32, channels: i32, data: &[u8]) -> Option<Image> {
    let channels = channels as usize;
    if w <= 0 || h <= 0 || bits != 8 || channels != if alpha { 4 } else { 3 } {
        return None;
    }
    let (w, h, stride) = (w as usize, h as usize, stride as usize);
    if stride < w * channels || data.len() < stride * (h - 1) + w * channels {
        return None;
    }
    let scale = (w.max(h) as f64 / f64::from(IMAGE_MAX)).max(1.0);
    let (ow, oh) = (((w as f64 / scale).round() as usize).max(1), ((h as f64 / scale).round() as usize).max(1));
    let mut rgba = Vec::with_capacity(ow * oh * 4);
    for oy in 0..oh {
        let (y0, y1) = (oy * h / oh, ((oy + 1) * h / oh).max(oy * h / oh + 1));
        for ox in 0..ow {
            let (x0, x1) = (ox * w / ow, ((ox + 1) * w / ow).max(ox * w / ow + 1));
            let mut sum = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &data[y * stride + x * channels..][..channels];
                    for c in 0..3 {
                        sum[c] += u32::from(p[c]);
                    }
                    sum[3] += if alpha { u32::from(p[3]) } else { 255 };
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            rgba.extend(sum.iter().map(|s| (s / n) as u8));
        }
    }
    Some(Image { width: ow as u32, height: oh as u32, rgba })
}

/// Keep the markup the notification spec allows (`b`, `i`, `u`, `a href`, `img` as its alt
/// text, `br`) as valid Pango markup, and escape everything else, so a stray `<` or `&` in
/// a message shows as text instead of breaking the label.
pub fn sanitize_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut open: Vec<&'static str> = Vec::new();
    let mut rest = input;
    while let Some(c) = rest.chars().next() {
        match c {
            '<' => {
                if let Some((tag, len)) = parse_tag(rest) {
                    match tag {
                        Tag::Open(name, href) => {
                            match href {
                                Some(href) => {
                                    out.push_str(&format!("<a href=\"{}\">", glib::markup_escape_text(&decode_entities(&href))))
                                }
                                None => out.push_str(&format!("<{name}>")),
                            }
                            open.push(name);
                        }
                        Tag::Close(name) => {
                            if open.contains(&name) {
                                while let Some(top) = open.pop() {
                                    out.push_str(&format!("</{top}>"));
                                    if top == name {
                                        break;
                                    }
                                }
                            }
                        }
                        Tag::Text(text) => out.push_str(&glib::markup_escape_text(&decode_entities(&text))),
                        Tag::Break => out.push('\n'),
                    }
                    rest = &rest[len..];
                    continue;
                }
                out.push_str("&lt;");
            }
            '>' => out.push_str("&gt;"),
            '&' => match entity_len(rest) {
                Some(len) => {
                    out.push_str(&rest[..len]);
                    rest = &rest[len..];
                    continue;
                }
                None => out.push_str("&amp;"),
            },
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    while let Some(top) = open.pop() {
        out.push_str(&format!("</{top}>"));
    }
    out
}

enum Tag {
    Open(&'static str, Option<String>),
    Close(&'static str),
    Text(String),
    Break,
}

/// Recognise one allowed tag at the start of `s`; returns it and its length in bytes.
fn parse_tag(s: &str) -> Option<(Tag, usize)> {
    let end = s.find('>')?;
    let inner = &s[1..end];
    // A tag starts right after `<`, so "a < b > c" stays text.
    let first = inner.chars().next()?;
    if inner.contains('<') || !(first.is_ascii_alphabetic() || first == '/') {
        return None;
    }
    let len = end + 1;
    let lower = inner.trim().to_ascii_lowercase();
    let (closing, body) = match lower.strip_prefix('/') {
        Some(b) => (true, b.trim()),
        None => (false, lower.trim_end_matches('/').trim()),
    };
    let name = body.split_whitespace().next().unwrap_or("");
    let known = match name {
        "b" => "b",
        "i" => "i",
        "u" => "u",
        "a" => "a",
        "br" => return Some((Tag::Break, len)),
        "img" if !closing => return Some((Tag::Text(attribute(inner, "alt").unwrap_or_default()), len)),
        _ => return None,
    };
    if closing {
        return Some((Tag::Close(known), len));
    }
    if known == "a" {
        return Some((Tag::Open("a", Some(attribute(inner, "href").unwrap_or_default())), len));
    }
    (body == name).then_some((Tag::Open(known, None), len))
}

/// Value of `name="…"` or `name='…'` inside a tag.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let after = lower[from..].trim_start();
        if !before_ok || !after.starts_with('=') {
            continue;
        }
        let value_start = tag.len() - after.len() + 1;
        let value = tag[value_start..].trim_start();
        let quote = value.chars().next()?;
        if quote == '"' || quote == '\'' {
            let v = &value[1..];
            return Some(v[..v.find(quote)?].to_owned());
        }
        return Some(value.split_whitespace().next().unwrap_or("").to_owned());
    }
    None
}

/// Length of a valid character reference at the start of `s` (`&amp;`, `&#38;`, `&#x26;`).
fn entity_len(s: &str) -> Option<usize> {
    let end = s.bytes().take(12).position(|b| b == b';')?;
    let name = &s[1..end];
    let ok = matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
        || name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")).is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()))
        || name.strip_prefix('#').is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
    ok.then_some(end + 1)
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match entity_len(rest) {
            Some(len) => {
                let name = &rest[1..len - 1];
                let c = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    n => n
                        .strip_prefix("#x")
                        .or_else(|| n.strip_prefix("#X"))
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .or_else(|| n.strip_prefix('#').and_then(|d| d.parse().ok()))
                        .and_then(char::from_u32),
                };
                match c {
                    Some(c) => out.push(c),
                    None => out.push_str(&rest[..len]),
                }
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::prelude::ToVariant;

    #[test]
    fn markup_keeps_allowed_tags_and_escapes_the_rest() {
        assert_eq!(sanitize_markup("Tom & Jerry <3"), "Tom &amp; Jerry &lt;3");
        assert_eq!(sanitize_markup("<b>bold</b> and <I>it</I>"), "<b>bold</b> and <i>it</i>");
        assert_eq!(sanitize_markup("<b>unclosed"), "<b>unclosed</b>");
        assert_eq!(sanitize_markup("stray</i> close"), "stray close");
        assert_eq!(sanitize_markup("<b><i>overlap</b></i>"), "<b><i>overlap</i></b>");
        assert_eq!(sanitize_markup("line<br/>next"), "line\nnext");
        assert_eq!(sanitize_markup("<img src=\"x.png\" alt=\"[cat]\"/> hi"), "[cat] hi");
        assert_eq!(sanitize_markup("<script>x</script>"), "&lt;script&gt;x&lt;/script&gt;");
        assert_eq!(sanitize_markup("<a href=\"https://x.org/?a=1&amp;b=2\">link</a>"), "<a href=\"https://x.org/?a=1&amp;b=2\">link</a>");
        assert_eq!(sanitize_markup("fish &amp; chips &#169; &bogus"), "fish &amp; chips &#169; &amp;bogus");
        // Whatever comes out must be valid label markup: GMarkup, and Pango markup once
        // GtkLabel has taken the links out.
        for s in ["<b>x", "a < b > c", "<a href='q\"'>q</a>", "&#xZZ;", "<u><b></u>", "<a href=x>y"] {
            let out = sanitize_markup(s);
            let mut pango = out.replace("</a>", "");
            while let Some(i) = pango.find("<a ") {
                let end = i + pango[i..].find('>').unwrap();
                pango.replace_range(i..=end, "");
            }
            assert!(gtk4::pango::parse_markup(&pango, '\0').is_ok(), "{s:?} -> {out:?}");
        }
    }

    #[test]
    fn hints_are_read() {
        let mut hints = HashMap::new();
        hints.insert("urgency".to_owned(), 2u8.to_variant());
        hints.insert("desktop-entry".to_owned(), "firefox".to_variant());
        hints.insert("value".to_owned(), 140i32.to_variant());
        hints.insert("x-dunst-stack-tag".to_owned(), "volume".to_variant());
        hints.insert("transient".to_owned(), true.to_variant());
        let actions = ["default", "Open", "reply", "Reply"].map(String::from).to_vec();
        let note = Note::from_call("Firefox".into(), "".into(), "Hi".into(), "b".into(), actions, &hints, -1);
        assert_eq!(note.urgency, Urgency::Critical);
        assert_eq!(note.desktop_entry, "firefox");
        assert_eq!(note.progress, Some(100));
        assert_eq!(note.stack_tag, "volume");
        assert!(note.transient && note.default_action);
        assert_eq!(note.actions, vec![("reply".to_owned(), "Reply".to_owned())]);
    }

    #[test]
    fn timeouts_follow_urgency_and_app_requests() {
        let c = cls_config::Notifications::default();
        let note = |urgency, expire_timeout| Note { urgency, expire_timeout, ..Note::default() };
        assert_eq!(note(Urgency::Normal, -1).timeout_ms(&c), Some(5000));
        assert_eq!(note(Urgency::Critical, -1).timeout_ms(&c), None);
        assert_eq!(note(Urgency::Normal, 0).timeout_ms(&c), None);
        assert_eq!(note(Urgency::Low, 1500).timeout_ms(&c), Some(1500));
        let strict = cls_config::Notifications { ignore_app_timeout: true, ..c };
        assert_eq!(note(Urgency::Low, 0).timeout_ms(&strict), Some(5000));
    }

    #[test]
    fn images_are_shrunk_to_rgba() {
        // 256x2 RGB, left half red, right half blue, rows padded to 800 bytes.
        let mut data = vec![0u8; 800 * 2];
        for y in 0..2 {
            for x in 0..256 {
                let p = &mut data[y * 800 + x * 3..][..3];
                p.copy_from_slice(if x < 128 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        let img = raw_image(256, 2, 800, false, 8, 3, &data).unwrap();
        assert_eq!((img.width, img.height), (128, 1));
        assert_eq!(&img.rgba[..4], &[255, 0, 0, 255]);
        assert_eq!(&img.rgba[img.rgba.len() - 4..], &[0, 0, 255, 255]);
        assert!(raw_image(10, 10, 5, false, 8, 3, &data).is_none());
    }

    #[test]
    fn ages_read_naturally() {
        let note = Note { time: 1000, ..Note::default() };
        assert_eq!(note.age(1030), "now");
        assert_eq!(note.age(1000 + 300), "5 min");
        assert_eq!(note.age(1000 + 7200), "2 h");
    }
}
