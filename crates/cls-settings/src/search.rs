//! "Search settings", like DMS. The index is the window itself: every titled row and group
//! on every page, read as you type, so a new option is searchable without a list to keep up
//! to date. Scoring follows DMS's SettingsSearchService: exact > plural > prefix > word start
//! > anywhere in the title, then the same with punctuation squashed out ("alttab" finds
//! Alt-Tab), then subtitles, then all words found somewhere around the option.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;

use crate::sidebar::{self, Entry};

const MAX_RESULTS: usize = 30;
/// How long a found option stays highlighted.
const HIGHLIGHT: Duration = Duration::from_millis(1400);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Page,
    Group,
    Row,
}

struct Hit {
    kind: Kind,
    page: &'static Entry,
    group: String,
    /// The collapsible row the option sits in: its title and subtitle.
    section: (String, String),
    title: String,
    subtitle: String,
    /// Text that only matches weakly: a page's keywords, an entry row's current text (keys).
    extra: String,
    target: glib::WeakRef<gtk::Widget>,
}

impl Hit {
    /// "Page › Group › Section" under the title, leaving out repeats.
    fn trail(&self) -> String {
        if self.kind == Kind::Page {
            return self.page.subtitle.to_owned();
        }
        let mut parts: Vec<&str> = vec![self.page.title];
        for part in [self.group.as_str(), self.section.0.as_str()] {
            if !part.is_empty() && part != self.title && !parts.contains(&part) {
                parts.push(part);
            }
        }
        parts.join(" › ")
    }
}

/// Matching, kept free of GTK so it can be tested.
mod score {
    const LABEL: [u32; 5] = [10_000, 9_500, 5_000, 3_000, 1_000];
    const SQUASHED: [u32; 5] = [9_000, 8_500, 4_500, 900, 900];
    pub const SUBTITLE: u32 = 250;
    pub const ALL_WORDS: u32 = 300;
    pub const EXTRA: u32 = 200;

    /// Lowercase, with British spellings folded to American ones, so "color" finds "colour".
    pub fn normalize(s: &str) -> String {
        let mut s = s.to_lowercase();
        for (uk, us) in [("colour", "color"), ("behaviour", "behavior"), ("centre", "center"), ("grey", "gray"), ("favourite", "favorite")] {
            if s.contains(uk) {
                s = s.replace(uk, us);
            }
        }
        s
    }

    pub fn squash(s: &str) -> String {
        s.chars().filter(|c| c.is_alphanumeric()).collect()
    }

    fn singular(s: &str) -> &str {
        if s.chars().count() <= 3 || !s.ends_with('s') || s.ends_with("ss") { s } else { &s[..s.len() - 1] }
    }

    fn starts_word(field: &str, q: &str) -> bool {
        field.match_indices(q).any(|(at, _)| at > 0 && field[..at].chars().next_back().is_some_and(|c| !c.is_alphanumeric()))
    }

    fn label_with(label: &str, q: &str, t: [u32; 5]) -> u32 {
        if q.is_empty() || label.is_empty() {
            0
        } else if label == q {
            t[0]
        } else if singular(label) == singular(q) {
            t[1]
        } else if label.starts_with(q) {
            t[2]
        } else if starts_word(label, q) {
            t[3]
        } else if label.contains(q) {
            t[4]
        } else {
            0
        }
    }

    /// How well a title matches; `title` and `q` are normalized.
    pub fn label(title: &str, q: &str) -> u32 {
        label_with(title, q, LABEL).max(label_with(&squash(title), &squash(q), SQUASHED))
    }

    /// Comma-separated keywords: exact 900, prefix 800, anywhere 400.
    pub fn keywords(keywords: &str, q: &str) -> u32 {
        keywords.split(',').map(str::trim).filter(|k| !k.is_empty()).fold(0, |best, k| {
            best.max(if k == q { 900 } else if k.starts_with(q) { 800 } else if k.contains(q) { 400 } else { 0 })
        })
    }

    pub struct Query {
        pub text: String,
        pub words: Vec<String>,
        pub squash: String,
    }

    impl Query {
        pub fn new(text: &str) -> Self {
            let text = normalize(text).split_whitespace().collect::<Vec<_>>().join(" ");
            Self { words: text.split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect(), squash: squash(&text), text }
        }
    }

    /// What one result offers to match, each normalized.
    #[derive(Default)]
    pub struct Fields {
        pub title: String,
        pub subtitle: String,
        /// The collapsible row around the option.
        pub section: String,
        /// The group: context, like the page, but not enough on its own.
        pub group: String,
        /// The page's name and keywords. Not its summary: that describes the page, not each
        /// option on it.
        pub page: String,
        /// Only for pages: their keywords score like DMS's.
        pub keywords: Option<String>,
        /// An entry's text (keybind keys), only a weak match.
        pub extra: String,
    }

    pub fn fields(f: &Fields, q: &Query) -> u32 {
        let mut s = label(&f.title, &q.text);
        if let Some(k) = &f.keywords {
            s = s.max(keywords(k, &q.text));
        }
        if f.subtitle.contains(&q.text) || (q.squash.len() > 2 && squash(&f.subtitle).contains(&q.squash)) {
            s = s.max(SUBTITLE);
        }
        if s == 0 && q.words.len() > 1 {
            // "bar size": every word somewhere around the option, ranked by how close to it.
            // At least one must be on the option or its section, or every option on the
            // Bars page (all in a group called Bar "main") would match.
            let mut near = 0;
            let all = q.words.iter().all(|w| {
                let w = w.as_str();
                let weight = if f.title.contains(w) {
                    30
                } else if f.subtitle.contains(w) {
                    15
                } else if f.section.contains(w) {
                    10
                } else if f.extra.contains(w) {
                    5
                } else if f.group.contains(w) {
                    1
                } else if f.page.contains(w) {
                    0
                } else {
                    return false;
                };
                near += weight;
                true
            });
            if all && near >= 5 {
                s = ALL_WORDS + near;
            }
        }
        if s == 0 && f.keywords.is_none() && q.squash.len() > 2 && squash(&f.extra).contains(&q.squash) {
            // Keys typed the way a keybind field shows them: "super+v".
            s = EXTRA;
        }
        s
    }
}

use score::Query;

fn score_hit(h: &Hit, q: &Query) -> u32 {
    let n = score::normalize;
    let page = n(&format!("{} {}", h.page.title, h.page.keywords));
    let f = score::Fields {
        title: n(&h.title),
        subtitle: n(&h.subtitle),
        section: n(&format!("{} {}", h.section.0, h.section.1)),
        group: n(&h.group),
        page,
        keywords: (h.kind == Kind::Page).then(|| n(h.page.keywords)),
        extra: if h.kind == Kind::Row { n(&h.extra) } else { String::new() },
    };
    score::fields(&f, q)
}

/// Row and group titles may be Pango markup.
fn plain(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

fn collect(stack: &gtk::Stack) -> Vec<Hit> {
    let mut out = Vec::new();
    for page in sidebar::entries() {
        let target = glib::WeakRef::new();
        target.set(stack.child_by_name(page.name).as_ref());
        out.push(Hit {
            kind: Kind::Page,
            page,
            group: String::new(),
            section: Default::default(),
            title: page.title.to_owned(),
            subtitle: page.subtitle.to_owned(),
            extra: String::new(),
            target,
        });
    }
    for page in sidebar::entries() {
        if let Some(w) = stack.child_by_name(page.name) {
            walk(&w, page, "", &Default::default(), &mut out);
        }
    }
    out
}

fn walk(w: &gtk::Widget, page: &'static Entry, group: &str, section: &(String, String), out: &mut Vec<Hit>) {
    if !w.is_visible() {
        return;
    }
    let hit = |kind, group: &str, title: String, subtitle: String, extra: String| {
        let target = glib::WeakRef::new();
        target.set(Some(w));
        Hit { kind, page, group: group.to_owned(), section: section.clone(), title, subtitle, extra, target }
    };
    if let Some(g) = w.downcast_ref::<adw::PreferencesGroup>() {
        let title = plain(&g.title());
        // A group named like its page adds nothing to the page itself.
        if !title.is_empty() && title != page.title {
            let description = g.description().map(|d| plain(&d)).unwrap_or_default();
            out.push(hit(Kind::Group, "", title.clone(), description, String::new()));
        }
        let group = if title.is_empty() { group.to_owned() } else { title };
        descend(w, page, &group, section, out);
        return;
    }
    if let Some(row) = w.downcast_ref::<adw::PreferencesRow>() {
        let title = plain(&row.title());
        // A collapsible row draws its header as a row of its own: that's the same option.
        if !section.0.is_empty() && title == section.0 && !w.is::<adw::ExpanderRow>() {
            return;
        }
        if !title.is_empty() {
            let subtitle = row
                .downcast_ref::<adw::ActionRow>()
                .and_then(|r| r.subtitle())
                .or_else(|| row.downcast_ref::<adw::ExpanderRow>().map(|r| r.subtitle()))
                .map(|s| plain(&s))
                .unwrap_or_default();
            let extra = row.downcast_ref::<adw::EntryRow>().map(|e| e.text().to_string()).unwrap_or_default();
            out.push(hit(Kind::Row, group, title.clone(), subtitle.clone(), extra));
            // Only expander rows hold more rows; the rest is the row's own insides.
            if w.is::<adw::ExpanderRow>() {
                descend(w, page, group, &(title, subtitle), out);
            }
        }
        return;
    }
    descend(w, page, group, section, out);
}

fn descend(w: &gtk::Widget, page: &'static Entry, group: &str, section: &(String, String), out: &mut Vec<Hit>) {
    let mut child = w.first_child();
    while let Some(c) = child {
        walk(&c, page, group, section, out);
        child = c.next_sibling();
    }
}

fn find(stack: &gtk::Stack, text: &str) -> Vec<Hit> {
    let q = Query::new(text);
    if q.text.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(u32, Hit)> =
        collect(stack).into_iter().filter_map(|h| Some((score_hit(&h, &q), h)).filter(|(s, _)| *s > 0)).collect();
    // Stable: equal scores keep page order, pages before the options on them.
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(MAX_RESULTS).map(|(_, h)| h).collect()
}

/// Show `hit`: open its page, unfold what hides it, scroll it into view and light it up.
fn jump(stack: &gtk::Stack, hit: &Hit) {
    let Some(target) = hit.target.upgrade() else { return };
    stack.set_visible_child_name(hit.page.name);
    if hit.kind == Kind::Page {
        return;
    }
    let mut ancestor = target.parent();
    while let Some(w) = ancestor {
        if let Some(expander) = w.downcast_ref::<adw::ExpanderRow>() {
            expander.set_expanded(true);
        }
        if w.is::<adw::PreferencesPage>() {
            break;
        }
        ancestor = w.parent();
    }
    reveal(target, 0);
}

/// Scroll once the page is laid out (it may have been hidden a moment ago).
fn reveal(target: gtk::Widget, tries: u32) {
    let delay = if tries == 0 { 90 } else { 40 };
    glib::timeout_add_local_once(Duration::from_millis(delay), move || {
        let scrolled = target.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
        let view = scrolled.as_ref().and_then(|s| s.child());
        let bounds = view.as_ref().filter(|_| target.is_mapped()).and_then(|v| target.compute_bounds(v));
        match (scrolled, bounds) {
            (Some(scrolled), Some(b)) => {
                let adj = scrolled.vadjustment();
                // A quarter down from the top leaves the option's neighbours in view.
                let y = adj.value() + f64::from(b.y()) - adj.page_size() * 0.25;
                adj.set_value(y.clamp(adj.lower(), (adj.upper() - adj.page_size()).max(adj.lower())));
                flash(&target);
            }
            _ if tries < 12 => reveal(target, tries + 1),
            _ => {}
        }
    });
}

fn flash(target: &gtk::Widget) {
    target.add_css_class("search-fade");
    target.add_css_class("search-hit");
    let weak = target.downgrade();
    glib::timeout_add_local_once(HIGHLIGHT, move || {
        let Some(w) = weak.upgrade() else { return };
        w.remove_css_class("search-hit");
        let weak = w.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(700), move || {
            if let Some(w) = weak.upgrade() {
                w.remove_css_class("search-fade");
            }
        });
    });
}

pub struct Search {
    pub entry: gtk::SearchEntry,
    /// The sidebar's content: the page list, or results while there is a query.
    pub view: gtk::Stack,
    results: gtk::ListBox,
    stack: gtk::Stack,
    hits: RefCell<Vec<Hit>>,
}

impl Search {
    /// `pages` is the normal sidebar; `on_jump` runs after a result is picked.
    pub fn new(stack: &gtk::Stack, pages: &impl IsA<gtk::Widget>, on_jump: impl Fn() + 'static) -> Rc<Self> {
        let entry = gtk::SearchEntry::builder()
            .placeholder_text("Search settings")
            .tooltip_text("Search every option (Ctrl+F)")
            .css_classes(["settings-search"])
            .build();
        let results = gtk::ListBox::builder().css_classes(["navigation-sidebar", "settings-sidebar"]).build();
        results.set_placeholder(Some(
            &gtk::Label::builder()
                .label("No settings match")
                .css_classes(["dim-label"])
                .margin_top(24)
                .wrap(true)
                .build(),
        ));
        let results_scroll = gtk::ScrolledWindow::builder()
            .child(&results)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let view = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        view.add_named(pages, Some("pages"));
        view.add_named(&results_scroll, Some("results"));
        view.set_visible_child_name("pages");

        let search = Rc::new(Self { entry, view, results, stack: stack.clone(), hits: RefCell::new(Vec::new()) });
        let on_jump = Rc::new(on_jump);
        {
            let weak = Rc::downgrade(&search);
            search.entry.connect_search_changed(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.refresh();
                }
            });
        }
        {
            let weak = Rc::downgrade(&search);
            let on_jump = on_jump.clone();
            search.results.connect_row_activated(move |_, row| {
                let Some(s) = weak.upgrade() else { return };
                s.open(row.index());
                on_jump();
            });
        }
        {
            // Enter opens the best match.
            let weak = Rc::downgrade(&search);
            search.entry.connect_activate(move |_| {
                let Some(s) = weak.upgrade() else { return };
                if !s.hits.borrow().is_empty() {
                    if let Some(row) = s.results.row_at_index(0) {
                        s.results.select_row(Some(&row));
                    }
                    s.open(0);
                    on_jump();
                }
            });
        }
        search.entry.connect_stop_search(|entry| entry.set_text(""));
        {
            // Down moves from the search box into the results.
            let weak = Rc::downgrade(&search);
            let keys = gtk::EventControllerKey::new();
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(s) = weak.upgrade() else { return glib::Propagation::Proceed };
                if key == gtk::gdk::Key::Down
                    && let Some(row) = s.results.row_at_index(0)
                {
                    row.grab_focus();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            search.entry.add_controller(keys);
        }
        search
    }

    /// Run the query again: after typing, and after the pages were rebuilt.
    pub fn refresh(&self) {
        let text = self.entry.text();
        let hits = if text.trim().is_empty() { Vec::new() } else { find(&self.stack, &text) };
        while let Some(row) = self.results.row_at_index(0) {
            self.results.remove(&row);
        }
        for hit in &hits {
            let Some(group) = sidebar::group_of_entry(hit.page.name) else { continue };
            let item = sidebar::item(group, hit.page, &hit.title, &hit.trail());
            let row = gtk::ListBoxRow::builder().child(&item).build();
            if !hit.subtitle.is_empty() && hit.kind != Kind::Page {
                row.set_tooltip_text(Some(&hit.subtitle));
            }
            self.results.append(&row);
        }
        *self.hits.borrow_mut() = hits;
        self.view.set_visible_child_name(if text.trim().is_empty() { "pages" } else { "results" });
    }

    fn open(&self, index: i32) {
        let target_gone = {
            let hits = self.hits.borrow();
            let Some(hit) = usize::try_from(index).ok().and_then(|i| hits.get(i)) else { return };
            let gone = hit.target.upgrade().is_none();
            if !gone {
                jump(&self.stack, hit);
            }
            gone
        };
        if target_gone {
            // The pages were rebuilt under the results; search again.
            self.refresh();
        }
    }

    /// Ctrl+F: put the cursor in the search box, keeping what was typed.
    pub fn focus(&self) {
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }
}

#[cfg(test)]
mod tests {
    use super::score::*;

    fn row(title: &str, subtitle: &str, group: &str, section: &str, page: &str) -> Fields {
        let n = normalize;
        Fields { title: n(title), subtitle: n(subtitle), group: n(group), section: n(section), page: n(page), ..Default::default() }
    }

    #[test]
    fn labels_rank_like_dms() {
        let q = |s: &str| Query::new(s).text;
        assert_eq!(label("dock", &q("Dock")), 10_000);
        assert_eq!(label("workspaces", &q("workspace")), 9_500);
        assert_eq!(label("window rounding", &q("wind")), 5_000);
        assert_eq!(label("window rounding", &q("round")), 3_000);
        assert_eq!(label("window rounding", &q("ound")), 1_000);
        assert_eq!(label("alt-tab", &q("alttab")), 9_000);
        assert_eq!(label("clock", &q("dock")), 0);
    }

    #[test]
    fn spelling_and_keywords() {
        assert_eq!(normalize("Colour palette"), "color palette");
        assert_eq!(Query::new("  Colour   Palette ").text, "color palette");
        assert_eq!(keywords("monitor, screen, refresh rate", "monitor"), 900);
        assert_eq!(keywords("monitor, screen, refresh rate", "refr"), 800);
        assert_eq!(keywords("monitor, screen, refresh rate", "rate"), 400);
        assert_eq!(keywords("monitor", "dock"), 0);
        assert_eq!(squash("super + v"), "superv");
    }

    #[test]
    fn several_words_need_one_near_the_option() {
        let bars = "Bars panel, taskbar";
        let q = Query::new("bar size");
        let thickness = row("Thickness", "Pixels", "Bar “main”", "Placement Edge, monitors, size and spacing", bars);
        let name = row("Name", "", "Bar “main”", "", bars);
        let new_bar = row("New bar", "Uses default settings for that edge", "Add a bar", "", bars);
        assert_eq!(fields(&new_bar, &q), 0, "\"size\" is nowhere near it");
        assert_eq!(fields(&thickness, &q), ALL_WORDS + 11);
        assert_eq!(fields(&name, &q), 0, "the page name alone isn't enough");
        let page = Fields { title: normalize("Bars"), subtitle: normalize("Edges, size, layout"), keywords: Some(String::new()), ..Default::default() };
        assert!(fields(&page, &q) > fields(&thickness, &q));
        // Keys as a keybind field shows them, typed without spaces.
        let keys = Fields { extra: normalize("SUPER + v"), ..row("Clipboard history", "", "Keybinds", "", "Keybinds") };
        assert_eq!(fields(&keys, &Query::new("super+v")), EXTRA);
    }
}
