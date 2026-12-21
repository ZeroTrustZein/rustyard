//! Local, deterministic search over the registry index. Searching for an
//! incumbent ("vscode", "grep", "Elasticsearch") finds what replaces it;
//! searching for a name, category or keyword finds applications directly.
//! A query of several words ("gpu terminal ligatures") ranks apps by how many
//! of its words they match.

use crate::features::{Feature, Named, State, Vocabulary, state_of};
use crate::manifest::{Kind, Relation};
use crate::platform::Os;
use crate::registry::{App, Incumbent, Index, normal_form, normalize, normalizes_to, normalizes_to_start};
use frizbee::{Config, Matcher};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Hit<'a> {
    pub app: &'a App,
    pub score: i64,
    /// Set when the hit is an alternative to what was searched for.
    pub replaces: Option<(String, Relation)>,
}

/// Words that say nothing about what an app does: "an app with a gui for
/// grep" is about grep and a GUI.
pub(crate) const FILLER: [&str; 30] = [
    "a",
    "an",
    "and",
    "any",
    "app",
    "apps",
    "application",
    "applications",
    "as",
    "by",
    "for",
    "from",
    "in",
    "is",
    "it",
    "like",
    "of",
    "on",
    "or",
    "program",
    "rust",
    "some",
    "that",
    "the",
    "to",
    "tool",
    "tools",
    "with",
    "written",
    "which",
];

/// Words that only say a named program is to be replaced: "a postman
/// alternative". Without a program, or after "and", they mean something:
/// "search and replace", "find and replace".
pub(crate) const REPLACING: [&str; 6] = [
    "alternative",
    "alternatives",
    "instead",
    "replace",
    "replacement",
    "replaces",
];

/// The next word that means something is left out rather than matched:
/// "without telemetry" must not find apps that mention telemetry.
pub(crate) const NEGATIONS: [&str; 4] = ["no", "non", "not", "without"];

pub fn search<'a>(index: &'a Index, query: &str, os: Option<Os>) -> Vec<Hit<'a>> {
    run(index, query, os).0
}

/// How search reads a query: the features its words name, those they ask to
/// leave out and the other words it matches. It is the reading [`search`]
/// ranks by, made by the same fixed rules; nothing is sent anywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading<'a> {
    pub features: Vec<Named<'a>>,
    pub without: Vec<Named<'a>>,
    pub other_words: Vec<String>,
}

pub fn read<'a>(index: &'a Index, query: &str) -> Reading<'a> {
    run(index, query, None).1
}

fn run<'a>(index: &'a Index, query: &str, os: Option<Os>) -> (Vec<Hit<'a>>, Reading<'a>) {
    let q = normalize(query);
    let (mut hits, reading) = if q.is_empty() {
        (everything(index), Reading::default())
    } else {
        found(index, query, &q, os)
    };
    for hit in &mut hits {
        if os.is_some_and(|o| hit.app.supports(o)) {
            hit.score += 20;
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(a.app.partial_rust().cmp(&b.app.partial_rust()))
            .then(b.app.meta.stars.cmp(&a.app.meta.stars))
            .then(a.app.manifest.name.cmp(&b.app.manifest.name))
    });
    (hits, reading)
}

fn everything(index: &Index) -> Vec<Hit<'_>> {
    index
        .apps
        .iter()
        .map(|app| Hit {
            app,
            score: 1,
            replaces: None,
        })
        .collect()
}

/// Apps that match a query that is not empty, unordered. A single word must
/// name something. Several words are also matched one by one, below what
/// matches the query as one name.
fn found<'a>(index: &'a Index, query: &str, q: &str, os: Option<Os>) -> (Vec<Hit<'a>>, Reading<'a>) {
    let incumbents = Incumbents::new(index);
    let vocabulary = match incumbents.get_normalized(q) {
        Some(_) => Vocabulary::new(&[]),
        None => Vocabulary::new(&index.features),
    };
    let several = words_of(query).count() > 1;
    let one_term = match several {
        true => None,
        false => vocabulary
            .get(query)
            .map(|f| Term::new(f, &words_of(query).collect::<Vec<_>>())),
    };
    let words: Vec<AppWords> = if several {
        index
            .apps
            .iter()
            .map(|app| AppWords::new(&incumbents, app, os))
            .collect()
    } else {
        Vec::new()
    };
    let wanted = several.then(|| Wanted::parse(query, &incumbents, &vocabulary, &words));
    let one_word: Vec<String> = query
        .split_whitespace()
        .map(normalize)
        .filter(|w| w.len() >= 2)
        .collect();
    let reading = match (&wanted, &one_term) {
        (Some(wanted), _) => wanted.reading(),
        (None, Some(term)) => Reading {
            features: vec![term.named()],
            ..Reading::default()
        },
        (None, None) => Reading {
            other_words: one_word.clone(),
            ..Reading::default()
        },
    };
    let hits: Vec<Hit> = index
        .apps
        .iter()
        .enumerate()
        .filter_map(|(at, app)| {
            let (whole, whole_replaces) = whole_query(&incumbents, app, q);
            let (score, replaces) = match &wanted {
                Some(_) if whole > 0 => (whole + WHOLE_ON_TOP, whole_replaces),
                Some(wanted) => wanted.score(&words[at]),
                None if whole > 0 => (whole, whole_replaces),
                None => {
                    let base = by_one_word(app, &one_word);
                    match &one_term {
                        Some(term) => (AppWords::new(&incumbents, app, os).one_word_term(term, base), None),
                        None => (base, None),
                    }
                }
            };
            (score > 0).then_some(Hit { app, score, replaces })
        })
        .collect();
    let hits = match hits.is_empty() {
        false => hits,
        true if wanted.is_some_and(|w| w.only_filler) => everything(index),
        true => misspelled(index, &incumbents, q),
    };
    (hits, reading)
}

/// Lifts what matches a query of several words as one name above all that
/// matches it word by word (at most 895), keeping its own order.
const WHOLE_ON_TOP: i64 = 1000;

/// The words of a query, lowercase, without punctuation.
pub(crate) fn words_of(query: &str) -> impl Iterator<Item = String> + '_ {
    query
        .split(|c: char| !c.is_alphanumeric())
        .map(normalize)
        .filter(|w| !w.is_empty())
}

/// Incumbents by every normalized name they go by. `Index::incumbent` scans
/// the whole list; search asks once per app and alternative.
struct Incumbents<'a>(HashMap<Cow<'a, str>, &'a Incumbent>);

impl<'a> Incumbents<'a> {
    fn new(index: &'a Index) -> Self {
        let mut map = HashMap::with_capacity(3 * index.incumbents.len());
        for inc in &index.incumbents {
            for name in [&inc.id, &inc.name].into_iter().chain(&inc.aliases) {
                let n = normal_form(name);
                if !n.is_empty() {
                    map.entry(n).or_insert(inc);
                }
            }
        }
        Incumbents(map)
    }

    fn get(&self, name: &str) -> Option<&'a Incumbent> {
        self.get_normalized(&normal_form(name))
    }

    fn get_normalized(&self, name: &str) -> Option<&'a Incumbent> {
        self.0.get(name).copied()
    }
}

fn label<'a>(inc: Option<&'a Incumbent>, alt: &'a str) -> &'a str {
    inc.map_or(alt, |i| i.name.as_str())
}

/// The query as one name: a program the app replaces, its maker, the app's
/// own name, id or programs, or one of its keywords.
fn whole_query(incumbents: &Incumbents, app: &App, q: &str) -> (i64, Option<(String, Relation)>) {
    let mut score = 0;
    let mut replaces = None;
    for alt in &app.manifest.alternatives_to {
        let alt_name = normal_form(alt.name());
        let inc = incumbents.get_normalized(&alt_name);
        let exact = inc.is_some_and(|i| i.matches_normalized(q)) || alt_name == q;
        let prefix =
            || q.len() >= 3 && (alt_name.starts_with(q) || inc.is_some_and(|i| normalizes_to_start(&i.name, q)));
        let maker = inc.and_then(|i| i.maker.as_deref());
        let base = if exact {
            1000
        } else if maker.is_some_and(|m| normalizes_to(m, q)) {
            750
        } else if prefix() {
            600
        } else if q.len() >= 3 && maker.is_some_and(|m| normalizes_to_start(m, q)) {
            550
        } else {
            0
        };
        if base > 0 {
            let s = base + if alt.relation() == Relation::Direct { 50 } else { 0 };
            if s > score {
                score = s;
                replaces = Some((label(inc, alt.name()), alt.relation()));
            }
        }
    }
    let name = normal_form(&app.manifest.name);
    let id = normal_form(app.id());
    let is_binary = app.manifest.binaries.iter().any(|b| normalizes_to(b, q));
    let name_score = if name == q || id == q || is_binary {
        900
    } else if name.starts_with(q) || id.starts_with(q) {
        700
    } else if q.len() >= 3 && (name.contains(q) || id.contains(q)) {
        500
    } else {
        0
    };
    if name_score > score {
        score = name_score;
        replaces = None;
    }
    let keyword_score = app
        .keywords()
        .iter()
        .map(|k| {
            if normalizes_to(k, q) {
                650
            } else if q.len() >= 3 && normalizes_to_start(k, q) {
                450
            } else {
                0
            }
        })
        .max()
        .unwrap_or(0);
    if keyword_score > score {
        score = keyword_score;
        replaces = None;
    }
    (score, replaces.map(|(label, relation)| (label.to_string(), relation)))
}

/// One word that names nothing: its category, keywords and description.
fn by_one_word(app: &App, words: &[String]) -> i64 {
    let Some(w) = words.first() else {
        return 0;
    };
    let mut score = 0;
    if app.keywords().iter().any(|k| normalizes_to(k, w)) {
        score += 100;
    }
    if app.manifest.category.as_deref().is_some_and(|c| normalizes_to(c, w)) {
        score += 150;
    }
    if special(app, w) {
        score += 150;
    }
    if raw_words(app.description()).any(|d| normalizes_to(d, w)) {
        score += 100;
    }
    score
}

/// What an app says about itself, as the words a query of several is
/// matched against.
struct AppWords<'a> {
    /// Words of the description and the name, in singular.
    description: Vec<Cow<'a, str>>,
    category: Cow<'a, str>,
    keywords: Vec<Cow<'a, str>>,
    names: Vec<Cow<'a, str>>,
    replaced: Vec<Replaced<'a>>,
    unofficial: bool,
    partial_rust: bool,
    /// What its claims say of each feature on the system searched for.
    claims: Vec<(&'a str, State)>,
}

impl<'a> AppWords<'a> {
    fn new(incumbents: &Incumbents<'a>, app: &'a App, os: Option<Os>) -> Self {
        let m = &app.manifest;
        AppWords {
            description: raw_words(app.description())
                .chain(raw_words(&m.name))
                .map(|w| in_singular(normal_form(w)))
                .collect(),
            category: m.category.as_deref().map(normal_form).unwrap_or_default(),
            keywords: app.keywords().iter().map(|k| normal_form(k)).collect(),
            names: [normal_form(&m.name), normal_form(app.id())]
                .into_iter()
                .chain(m.binaries.iter().map(|b| normal_form(b)))
                .filter(|n| !n.is_empty())
                .collect(),
            replaced: m
                .alternatives_to
                .iter()
                .map(|alt| {
                    let normalized = normal_form(alt.name());
                    let incumbent = incumbents.get_normalized(&normalized);
                    Replaced {
                        incumbent,
                        normalized,
                        label: label(incumbent, alt.name()),
                        relation: alt.relation(),
                    }
                })
                .collect(),
            unofficial: app.unofficial().is_some(),
            partial_rust: app.partial_rust(),
            claims: app
                .meta
                .features
                .iter()
                .filter(|c| c.holds_on(os))
                .map(|c| (c.feature.as_str(), c.state))
                .collect(),
        }
    }

    /// The last claim for a feature decides.
    fn claim(&self, feature: &Feature) -> Option<State> {
        let claimed = self.claims.iter().rev().find(|(id, _)| *id == feature.id);
        claimed.map(|(_, state)| *state)
    }

    fn has(&self, feature: &Feature) -> bool {
        self.claim(feature).is_some_and(State::has)
    }

    /// Whether the app is known not to have a feature: a "no", or only
    /// planned.
    fn lacks(&self, feature: &Feature) -> bool {
        matches!(self.claim(feature), Some(State::No | State::Planned))
    }

    /// How much of a feature named among other words the app matches. A
    /// claim decides it, a "no" included. With none, its own words can
    /// still name the feature by any of its names, or match the words typed
    /// for it one by one, as if no feature were named.
    fn term_match(&self, term: &Term) -> Matched {
        let full = |each: i64| Matched {
            weight: term.weight(),
            strength: each * term.width(),
        };
        match self.claim(term.feature) {
            Some(State::Yes) => full(CLAIMED),
            Some(State::Partial | State::Plugin) => full(CLAIMED - 10),
            Some(State::Planned | State::No) => Matched::default(),
            None => {
                let named = term
                    .forms
                    .iter()
                    .map(|form| form.iter().map(|w| self.strength(w)).min().unwrap_or(0))
                    .max()
                    .unwrap_or(0);
                match named {
                    0 => matches(self, &term.words, &[]),
                    s => full(s),
                }
            }
        }
    }

    /// The score of a one-word query that names a feature, from `base`, the
    /// app's score for the word itself.
    fn one_word_term(&self, term: &Term, base: i64) -> i64 {
        match self.claim(term.feature) {
            Some(State::Yes) => base + 150,
            Some(State::Partial | State::Plugin) => base + 100,
            Some(State::Planned | State::No) if base > 0 => (base - AVOIDED).max(1),
            Some(State::Planned | State::No) => 0,
            None if base == 0 => self.term_match(term).strength,
            None => base,
        }
    }

    /// The word says something the app says about itself, not counting
    /// what it replaces.
    fn mentions(&self, w: &str) -> bool {
        same_word(&self.category, w) || self.keywords.iter().any(|k| same_word(k, w)) || self.says(singular(w))
    }

    fn says(&self, w: &str) -> bool {
        self.description.iter().any(|d| d == w)
    }

    fn replaces(&self, inc: &Incumbent) -> Option<Relation> {
        self.replaced
            .iter()
            .filter(|r| r.incumbent.is_some_and(|i| std::ptr::eq(i, inc)))
            .map(|r| r.relation)
            .max_by_key(|r| *r == Relation::Direct)
    }

    /// What the app replaces that one of `words` names, direct first.
    fn replaced_by_word(&self, words: &[String]) -> Option<&Replaced<'a>> {
        self.replaced
            .iter()
            .filter(|r| words.iter().any(|w| r.named_by(w)))
            .max_by_key(|r| r.relation == Relation::Direct)
    }

    /// How strongly the app matches one word, 0 for not at all.
    fn strength(&self, w: &str) -> i64 {
        if self.replaced.iter().any(|r| r.named_by(w)) || self.names.iter().any(|n| n == w) {
            100
        } else if self.keywords.iter().any(|k| same_word(k, w)) {
            80
        } else if same_word(&self.category, w)
            || (w == "unofficial" && self.unofficial)
            || ((w == "partial" || w == "partly") && self.partial_rust)
        {
            60
        } else if self.says(singular(w)) {
            50
        } else if w.len() >= 3 && self.keywords.iter().any(|k| k.starts_with(w)) {
            40
        } else {
            0
        }
    }
}

/// A program an app replaces, by the name its manifest uses.
struct Replaced<'a> {
    incumbent: Option<&'a Incumbent>,
    normalized: Cow<'a, str>,
    label: &'a str,
    relation: Relation,
}

impl Replaced<'_> {
    fn named_by(&self, w: &str) -> bool {
        self.normalized == w || self.incumbent.is_some_and(|i| i.matches_normalized(w))
    }
}

/// A feature named in a query, with the words its names are made of, so an
/// app nobody has made a claim for can still match it by what it says of
/// itself. Names that say "no" or "without" are left out: an app that
/// mentions telemetry is not one without it.
struct Term<'a> {
    feature: &'a Feature,
    forms: Vec<Vec<String>>,
    /// The words typed for it, as typed.
    said: String,
    /// Those of them that mean something.
    words: Vec<String>,
}

impl<'a> Term<'a> {
    fn new(feature: &'a Feature, typed: &[String]) -> Self {
        let forms = feature
            .terms()
            .map(|t| words_of(t).collect::<Vec<_>>())
            .filter(|form| form.iter().all(|w| means_something(w)))
            .collect();
        Term {
            feature,
            forms,
            said: typed.join(" "),
            words: typed.iter().filter(|w| means_something(w)).cloned().collect(),
        }
    }

    /// How many words it stands for: a feature named by two words counts
    /// as two.
    fn width(&self) -> i64 {
        self.words.len().max(1) as i64
    }

    fn weight(&self) -> i64 {
        WORD * self.width()
    }

    fn named(&self) -> Named<'a> {
        Named {
            feature: self.feature,
            words: self.said.clone(),
        }
    }
}

/// A word search matches on: not filler, not a negation, two letters or
/// more.
fn means_something(w: &str) -> bool {
    w.len() >= 2 && !FILLER.contains(&w) && !NEGATIONS.contains(&w)
}

/// How strongly a claim matches the words of its feature: below an app
/// that says the word itself (50 for its description), so that between an
/// app of the kind asked for and one known to have the feature, the kind
/// wins: "editor no telemetry" lists editors first.
const CLAIMED: i64 = 45;

/// How far an app drops that has a feature the query asks to leave out, or
/// lacks one it asks for: below apps that match as well without that, but
/// still found.
const AVOIDED: i64 = 300;

/// A query of several words, read as the programs it names and the other
/// words that mean something.
struct Wanted<'a> {
    /// Programs to replace: "VS Code" in "open source VS Code alternative".
    programs: Vec<&'a Incumbent>,
    /// The other words that mean something, each once. A negated word is
    /// left out, unless it is all the query says ("no telemetry").
    needs: Vec<String>,
    /// The words of the programs' names. Apps that do not replace a program
    /// can still match them: "markdown editor" names Typora, and markdown
    /// editors that do not replace it still count.
    named: Vec<String>,
    /// `needs`, then `named`.
    words: Vec<String>,
    /// Features it names: "gpu rendering", "vi mode".
    terms: Vec<Term<'a>>,
    /// Features it asks to leave out: "without telemetry".
    avoid: Vec<Named<'a>>,
    /// Every word is filler, such as "written in rust": every app fits.
    only_filler: bool,
}

impl<'a> Wanted<'a> {
    /// Up to this many words in a row can name one program ("visual studio
    /// code").
    const LONGEST_NAME: usize = 4;

    fn parse(query: &str, incumbents: &Incumbents<'a>, vocabulary: &Vocabulary<'a>, apps: &[AppWords]) -> Self {
        let words: Vec<String> = words_of(query).collect();
        let asks_to_replace =
            |at: usize| REPLACING.contains(&words[at].as_str()) && (at == 0 || words[at - 1] != "and");
        let replacing = (0..words.len()).any(asks_to_replace);
        let mut programs: Vec<&Incumbent> = Vec::new();
        let mut needs: Vec<String> = Vec::new();
        let mut named: Vec<String> = Vec::new();
        let mut negated_words: Vec<String> = Vec::new();
        let mut asked: Vec<String> = Vec::new();
        let mut terms: Vec<Term> = Vec::new();
        let mut avoid: Vec<Named> = Vec::new();
        let mut negated = false;
        let mut i = 0;
        let program_at = |i: usize| {
            (1..=Self::LONGEST_NAME.min(words.len() - i)).rev().find_map(|n| {
                let inc = incumbents.get_normalized(&words[i..i + n].concat())?;
                (n > 1 || replacing || names_a_program(inc, &words[i], apps)).then_some((inc, n))
            })
        };
        while i < words.len() {
            let w = &words[i];
            let feature = vocabulary
                .at(&words, i)
                .filter(|(_, n)| program_at(i).is_none_or(|(_, program)| program < *n));
            if let Some((feature, n)) = feature {
                if std::mem::take(&mut negated) {
                    if !avoid.iter().any(|f| f.feature.id == feature.id) {
                        avoid.push(Term::new(feature, &words[i..i + n]).named());
                    }
                    push_new(&mut negated_words, &words[i..i + n]);
                } else if !terms.iter().any(|t| t.feature.id == feature.id) {
                    terms.push(Term::new(feature, &words[i..i + n]));
                }
                i += n;
                continue;
            }
            if NEGATIONS.contains(&w.as_str()) {
                negated = true;
                i += 1;
                continue;
            }
            if FILLER.contains(&w.as_str()) || w.len() < 2 {
                i += 1;
                continue;
            }
            let program = program_at(i);
            let n = program.map_or(1, |(_, n)| n);
            if asks_to_replace(i) {
                asked.push(w.clone());
            }
            if std::mem::take(&mut negated) {
                push_new(&mut negated_words, &words[i..i + n]);
            } else if let Some((inc, _)) = program {
                if !programs.iter().any(|p| std::ptr::eq(*p, inc)) {
                    programs.push(inc);
                }
                push_new(&mut named, &words[i..i + n]);
            } else {
                push_new(&mut needs, &words[i..i + n]);
            }
            i += n;
        }
        if !programs.is_empty() {
            needs.retain(|w| !asked.contains(w));
        }
        if programs.is_empty() && needs.is_empty() && terms.is_empty() {
            needs = negated_words;
        }
        let all_words = needs.iter().chain(&named).cloned().collect();
        let only_filler = !words.is_empty() && words.iter().all(|w| FILLER.contains(&w.as_str()));
        Wanted {
            programs,
            needs,
            named,
            words: all_words,
            terms,
            avoid,
            only_filler,
        }
    }

    fn score(&self, app: &AppWords) -> (i64, Option<(String, Relation)>) {
        let (score, replaces) = self.score_words(app);
        let sinks = score > 0
            && (self.avoid.iter().any(|f| app.has(f.feature)) || self.terms.iter().any(|t| app.lacks(t.feature)));
        match sinks {
            true => ((score - AVOIDED).max(1), replaces),
            false => (score, replaces),
        }
    }

    fn reading(&self) -> Reading<'a> {
        let mut other_words = self.needs.clone();
        push_new(&mut other_words, &self.named);
        Reading {
            features: self.terms.iter().map(Term::named).collect(),
            without: self.avoid.clone(),
            other_words,
        }
    }

    /// Apps that replace a named program come first, direct replacements
    /// before partial ones and then by the other words. Then apps by how
    /// many of the other words they match: for "terminal file manager", file
    /// managers before terminal emulators.
    fn score_words(&self, app: &AppWords) -> (i64, Option<(String, Relation)>) {
        let replaced = self
            .programs
            .iter()
            .filter_map(|p| app.replaces(p).map(|r| (*p, r)))
            .max_by_key(|(_, r)| *r == Relation::Direct);
        if let Some((inc, relation)) = replaced {
            let direct = if relation == Relation::Direct { 50 } else { 0 };
            let m = matches(app, &self.needs, &self.terms);
            let words = match weight(self.needs.len(), &self.terms) {
                0 => 0,
                all => (25 * m.weight + WORD * (m.strength / 5)) / all,
            };
            return (800 + direct + words, Some((inc.name.clone(), relation)));
        }
        let words = &self.words;
        let m = matches(app, words, &self.terms);
        if m.weight == 0 {
            return (0, None);
        }
        let n = words.len() as i64 + self.terms.iter().map(Term::width).sum::<i64>();
        let all = weight(words.len(), &self.terms);
        let named = app.replaced_by_word(words);
        let direct = if named.is_some_and(|r| r.relation == Relation::Direct) {
            25
        } else {
            0
        };
        (
            550 * m.weight / all + m.strength / n + direct,
            named.map(|r| (r.label.to_string(), r.relation)),
        )
    }
}

/// What a word of a query weighs. A feature weighs as much as the words
/// that named it, so "task runner for the terminal" is about task runners.
const WORD: i64 = 2;

fn weight(words: usize, terms: &[Term]) -> i64 {
    WORD * words as i64 + terms.iter().map(Term::weight).sum::<i64>()
}

/// How much of a query an app matches, by [`weight`], and how strongly in
/// all.
#[derive(Debug, Clone, Copy, Default)]
struct Matched {
    weight: i64,
    strength: i64,
}

fn matches(app: &AppWords, words: &[String], terms: &[Term]) -> Matched {
    let words = words
        .iter()
        .map(|w| app.strength(w))
        .filter(|&s| s > 0)
        .map(|s| Matched {
            weight: WORD,
            strength: s,
        });
    words
        .chain(terms.iter().map(|t| app.term_match(t)))
        .fold(Matched::default(), |m, t| Matched {
            weight: m.weight + t.weight,
            strength: m.strength + t.strength,
        })
}

fn push_new(list: &mut Vec<String>, words: &[String]) {
    for w in words {
        if w.len() >= 2 && !FILLER.contains(&w.as_str()) && !list.contains(w) {
            list.push(w.clone());
        }
    }
}

/// Whether a single word that is also a program's name means that program.
/// "postman" and "tmux" do. "terminal" and "code" are names too, but far
/// more apps use them to describe themselves than replace the program. A
/// query that asks to replace something ("git alternative") always means
/// the program.
fn names_a_program(inc: &Incumbent, w: &str, apps: &[AppWords]) -> bool {
    let replacing = apps.iter().filter(|a| a.replaces(inc).is_some()).count();
    let mentioning = apps.iter().filter(|a| a.mentions(w)).count();
    mentioning * 100 < 3 * apps.len() || mentioning <= 3 * replacing
}

/// The words of a text as written. Every one normalizes to something.
fn raw_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// Words that find labels rather than text: "unofficial" clients and
/// "partly" Rust apps.
fn special(app: &App, w: &str) -> bool {
    (w == "unofficial" && app.unofficial().is_some()) || ((w == "partial" || w == "partly") && app.partial_rust())
}

/// Equal, or equal once a plural "s" or an "ing" is dropped: "ligatures"
/// and "ligature", "benchmarking" and "benchmark". Short words keep theirs:
/// "news" is not "new", "string" is not "str".
fn same_word(a: &str, b: &str) -> bool {
    !a.is_empty() && (a == b || singular(a) == singular(b))
}

fn in_singular(w: Cow<str>) -> Cow<str> {
    match w {
        Cow::Borrowed(w) => singular(w).into(),
        Cow::Owned(mut w) => {
            w.truncate(singular(&w).len());
            w.into()
        }
    }
}

pub(crate) fn singular(w: &str) -> &str {
    let w = if w.len() > 4 && w.ends_with('s') && !w.ends_with("ss") {
        &w[..w.len() - 1]
    } else {
        w
    };
    if w.len() >= 7 && w.ends_with("ing") {
        &w[..w.len() - 3]
    } else {
        w
    }
}

/// Narrows search results. Every field left `None` lets everything through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only apps Rustyard can install on this system.
    pub os: Option<Os>,
    /// Only desktop apps (`true`) or only programs without a window (`false`).
    pub gui: Option<bool>,
    pub kind: Option<Kind>,
    pub license: Option<LicenseFamily>,
}

impl Filter {
    pub fn allows(&self, app: &App) -> bool {
        self.os.is_none_or(|os| app.supports(os))
            && self.gui.is_none_or(|gui| app.manifest.gui == gui)
            && self.kind.is_none_or(|kind| app.manifest.kind == kind)
            && self
                .license
                .is_none_or(|family| app.meta.license.as_deref().and_then(LicenseFamily::of) == Some(family))
    }
}

/// A search with all people can ask for besides words: filters, and
/// features an app must have or must not have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    /// The system to rank apps for and to read feature claims for.
    pub os: Option<Os>,
    pub filter: Filter,
    /// Only apps in this category, compared as search compares words.
    pub category: Option<String>,
    /// Ids of features every app found must be known to have, at least in
    /// part.
    pub need: Vec<String>,
    /// Ids of features no app found may be known to have.
    pub without: Vec<String>,
    /// Also keep apps no claim speaks of for a needed feature, after the
    /// apps known to have them all.
    pub include_unknown: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found<'a> {
    pub hits: Vec<Hit<'a>>,
    /// The features the words name. Apps known to have them rank higher
    /// and apps known to lack them lower; none is required.
    pub read: Vec<&'a Feature>,
    /// The features the words ask to leave out ("without telemetry"). Apps
    /// known to have them rank lower; none is left out.
    pub read_without: Vec<&'a Feature>,
    /// Apps left out only because no claim says whether they have a needed
    /// feature.
    pub unknown_left_out: usize,
}

/// Searches like [`search`], then keeps what `q` allows. With features
/// needed, apps known to have them all fully come first, then those that
/// have some only in part or with a plugin, then (when asked) those nobody
/// has checked.
pub fn find<'a>(index: &'a Index, q: &Query) -> Found<'a> {
    let mut unknown_left_out = 0;
    let mut tiers: Vec<(u8, Hit)> = Vec::new();
    let category = q.category.as_deref().map(normalize).filter(|c| !c.is_empty());
    let (hits, reading) = run(index, &q.text, q.os);
    for hit in hits {
        let in_category = category.as_ref().is_none_or(|c| {
            hit.app
                .manifest
                .category
                .as_deref()
                .is_some_and(|of| normalizes_to(of, c))
        });
        if !in_category || !q.filter.allows(hit.app) {
            continue;
        }
        if q.without
            .iter()
            .any(|f| state_of(hit.app, f, q.os).is_some_and(State::has))
        {
            continue;
        }
        let states: Vec<Option<State>> = q.need.iter().map(|f| state_of(hit.app, f, q.os)).collect();
        if states.iter().flatten().any(|s| !s.has()) {
            continue;
        }
        let unknown = states.iter().any(Option::is_none);
        if unknown && !q.include_unknown {
            unknown_left_out += 1;
            continue;
        }
        let tier = if unknown {
            2
        } else if states.iter().all(|s| *s == Some(State::Yes)) {
            0
        } else {
            1
        };
        tiers.push((tier, hit));
    }
    tiers.sort_by_key(|(tier, _)| *tier);
    Found {
        hits: tiers.into_iter().map(|(_, hit)| hit).collect(),
        read: reading.features.iter().map(|n| n.feature).collect(),
        read_without: reading.without.iter().map(|n| n.feature).collect(),
        unknown_left_out,
    }
}

/// The most features `need` or `without` may name.
pub const MOST_FEATURES: usize = 10;

/// `need` and `without` given by id, name or alias, as ids for [`Query`].
/// Each takes at most [`MOST_FEATURES`], and no feature may be in both.
pub fn needs(
    index: &Index,
    need: &[impl AsRef<str>],
    without: &[impl AsRef<str>],
) -> Result<(Vec<String>, Vec<String>), String> {
    let need = feature_ids(index, need).map_err(|e| format!("need: {e}"))?;
    let without = feature_ids(index, without).map_err(|e| format!("without: {e}"))?;
    for (key, ids) in [("need", &need), ("without", &without)] {
        if ids.len() > MOST_FEATURES {
            return Err(format!("{key} takes at most {MOST_FEATURES} features"));
        }
    }
    if let Some(both) = need.iter().find(|id| without.contains(id)) {
        return Err(format!("`{both}` cannot be both needed and left out"));
    }
    Ok((need, without))
}

/// The ids of features given by id, name or alias ("vi mode" is
/// `vim-keybindings`), each once. An unknown one is an error that names the
/// closest.
pub fn feature_ids(index: &Index, names: &[impl AsRef<str>]) -> Result<Vec<String>, String> {
    let vocabulary = Vocabulary::new(&index.features);
    let mut ids: Vec<String> = Vec::new();
    for name in names.iter().map(|n| n.as_ref().trim()).filter(|n| !n.is_empty()) {
        let Some(feature) = vocabulary.get(name) else {
            let closest: Vec<&str> = vocabulary.closest(name, 3).iter().map(|f| f.id.as_str()).collect();
            return Err(match closest.as_slice() {
                [] => format!("unknown feature `{name}`"),
                ids => format!("unknown feature `{name}` (closest: {})", ids.join(", ")),
            });
        };
        if !ids.contains(&feature.id) {
            ids.push(feature.id.clone());
        }
    }
    Ok(ids)
}

/// Whether a license lets others use the code in closed software
/// (`permissive`) or requires changes to stay open (`copyleft`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LicenseFamily {
    Permissive,
    Copyleft,
}

impl LicenseFamily {
    /// The family of an SPDX id as GitHub reports it; `None` for licenses
    /// that are neither or unknown.
    pub fn of(spdx: &str) -> Option<LicenseFamily> {
        let id = spdx.to_ascii_uppercase();
        const PERMISSIVE: [&str; 12] = [
            "MIT",
            "MIT-0",
            "APACHE-2.0",
            "BSD-2-CLAUSE",
            "BSD-3-CLAUSE",
            "0BSD",
            "ISC",
            "ZLIB",
            "UNLICENSE",
            "CC0-1.0",
            "BSL-1.0",
            "WTFPL",
        ];
        const COPYLEFT: [&str; 7] = ["GPL-", "AGPL-", "LGPL-", "MPL-", "EUPL-", "OSL-", "CDDL-"];
        if PERMISSIVE.contains(&id.as_str()) {
            Some(LicenseFamily::Permissive)
        } else if COPYLEFT.iter().any(|p| id.starts_with(p)) {
            Some(LicenseFamily::Copyleft)
        } else {
            None
        }
    }
}

/// Apps whose name, program or replaced software is close to `q`, for when
/// nothing matches it as typed: "zelij" finds zellij, "elastisearch" what
/// replaces Elasticsearch. Below 70% of what `q` scores against itself,
/// frizbee's matches on this registry were noise ("dicsord" finding vivid and
/// servo).
fn misspelled<'a>(index: &'a Index, incumbents: &Incumbents, q: &str) -> Vec<Hit<'a>> {
    let len = q.chars().count();
    if len < 4 {
        return Vec::new();
    }
    let typos = if len < 7 { 1 } else { 2 };
    let mut matcher = Matcher::new(q, &Config::default().max_typos(Some(typos)));
    let perfect = matcher.match_one(q, 0).map_or(0, |m| i64::from(m.score));
    index
        .apps
        .iter()
        .filter_map(|app| {
            let m = &app.manifest;
            let names = [m.name.as_str(), app.id()]
                .into_iter()
                .chain(m.binaries.iter().map(String::as_str));
            let own = closest(&mut matcher, perfect, names);
            let replaced = m
                .alternatives_to
                .iter()
                .map(|alt| {
                    let inc = incumbents.get(alt.name());
                    let names = std::iter::once(alt.name())
                        .chain(inc.map(|i| i.name.as_str()))
                        .chain(inc.into_iter().flat_map(|i| i.aliases.iter().map(String::as_str)));
                    (closest(&mut matcher, perfect, names), alt, inc)
                })
                .max_by_key(|(score, alt, _)| (*score, alt.relation() == Relation::Direct))
                .filter(|(score, ..)| *score > own);
            match replaced {
                Some((score, alt, inc)) => Some(Hit {
                    app,
                    score,
                    replaces: Some((label(inc, alt.name()).to_string(), alt.relation())),
                }),
                None => (own > 0).then_some(Hit {
                    app,
                    score: own,
                    replaces: None,
                }),
            }
        })
        .collect()
}

/// The best score among `names`, or 0 when none comes within 70% of a
/// perfect match.
fn closest<'n>(matcher: &mut Matcher, perfect: i64, names: impl Iterator<Item = &'n str>) -> i64 {
    names
        .filter_map(|n| matcher.match_one(normal_form(n).as_ref(), 0))
        .map(|m| i64::from(m.score))
        .filter(|&score| score * 10 >= perfect * 7)
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{Index, bundled};

    fn index() -> Index {
        Index::parse(bundled().as_bytes()).unwrap()
    }

    fn top(q: &str) -> String {
        search(&index(), q, None)
            .first()
            .map(|h| h.app.id().to_string())
            .unwrap_or_default()
    }

    #[test]
    fn multiword_search_prefers_direct_in_either_manifest_order() {
        let mut index = index();
        index.apps.retain(|app| app.id() == "bandwhich");
        for _ in 0..2 {
            let hits = search(&index, "nethogs iftop", None);
            assert_eq!(hits[0].replaces.as_ref().unwrap().1, Relation::Direct);
            index.apps[0].manifest.alternatives_to.reverse();
        }
    }

    #[test]
    fn finds_alternatives_from_spec() {
        assert_eq!(top("VS Code"), "zed");
        assert_eq!(top("vscode"), "zed");
        assert_eq!(top("grep"), "ripgrep");
        assert_eq!(top("ls"), "eza");
        assert_eq!(top("cat"), "bat");
        assert_eq!(top("find"), "fd");
        assert_eq!(top("tmux"), "zellij");
        assert_eq!(top("bash"), "nushell");
        assert_eq!(top("git"), "jj");
        let es: Vec<String> = search(&index(), "Elasticsearch", None)
            .iter()
            .take(2)
            .map(|h| h.app.id().into())
            .collect();
        assert!(
            es.contains(&"meilisearch".to_string()) && es.contains(&"quickwit".to_string()),
            "{es:?}"
        );
    }

    #[test]
    fn finds_apps_by_keyword() {
        let mut index = index();
        assert!(search(&index, "teleprompter", None).is_empty());
        let id = index.apps[0].id().to_string();
        index.apps[0].meta.keywords = vec!["slides".into(), "teleprompter".into()];
        let top = |q: &str| search(&index, q, None).first().map(|h| h.app.id().to_string());
        assert_eq!(top("teleprompter").as_deref(), Some(id.as_str()));
        assert_eq!(top("telepr").as_deref(), Some(id.as_str()));
        let hits = search(&index, "teleprompter maker", None);
        assert!(hits.iter().any(|h| h.app.id() == id && h.replaces.is_none()));
    }

    #[test]
    fn finds_what_replaces_a_companys_software() {
        let mut index = index();
        assert!(search(&index, "jetbrains", None).is_empty());
        let intellij = index.incumbents.iter_mut().find(|i| i.id == "intellij-idea").unwrap();
        intellij.maker = Some("JetBrains".into());
        let hits = search(&index, "JetBrains", None);
        assert!(!hits.is_empty());
        for h in &hits {
            assert_eq!(
                h.replaces.as_ref().unwrap().0,
                "IntelliJ IDEA Ultimate",
                "{}",
                h.app.id()
            );
        }
        assert_eq!(search(&index, "jet", None)[0].app.id(), hits[0].app.id());
        assert!(search(&index, "je", None).iter().all(|h| h.replaces.is_none()));
    }

    #[test]
    fn finds_unofficial_clients() {
        let mut index = index();
        assert!(search(&index, "unofficial", None).is_empty());
        let id = index.apps[0].id().to_string();
        index.apps[0].meta.unofficial = Some("Instagram".into());
        let hits: Vec<&str> = search(&index, "unofficial", None).iter().map(|h| h.app.id()).collect();
        assert_eq!(hits, [id.as_str()]);
    }

    #[test]
    fn partial_rust_is_findable_and_ranks_after_the_rest() {
        let mut index = index();
        assert!(search(&index, "partly", None).is_empty());
        // The most starred app, which leads an equal-scored list.
        let first = search(&index, "", None)[0].app.id().to_string();
        index
            .apps
            .iter_mut()
            .find(|a| a.id() == first)
            .unwrap()
            .meta
            .partial_rust = true;
        let hits: Vec<&str> = search(&index, "partial", None).iter().map(|h| h.app.id()).collect();
        assert_eq!(hits, [first.as_str()]);
        assert_eq!(search(&index, "", None).last().unwrap().app.id(), first);
    }

    #[test]
    fn finds_by_name_and_reports_relation() {
        assert_eq!(top("ripgrep"), "ripgrep");
        assert_eq!(top("replace grep"), "ripgrep");
        assert_eq!(top("rg"), "ripgrep");
        let idx = index();
        let h = search(&idx, "grep", None);
        assert!(h[0].replaces.is_some());
    }

    #[test]
    fn misspelled_names_find_the_app() {
        assert_eq!(top("zelij"), "zellij");
        assert_eq!(top("ripgrp"), "ripgrep");
        assert_eq!(top("ripgerp"), "ripgrep");
        assert_eq!(top("helx"), "helix");
        let idx = index();
        assert!(search(&idx, "zelij", None)[0].replaces.is_none());
    }

    #[test]
    fn a_misspelled_incumbent_finds_what_replaces_it() {
        let idx = index();
        let hits = search(&idx, "elastisearch", None);
        let ids: Vec<&str> = hits.iter().take(2).map(|h| h.app.id()).collect();
        assert!(ids.contains(&"meilisearch") && ids.contains(&"quickwit"), "{ids:?}");
        assert_eq!(hits[0].replaces.as_ref().unwrap().0, "Elasticsearch");
    }

    #[test]
    fn misspellings_do_not_change_what_already_matches() {
        let idx = index();
        let names: Vec<&str> = search(&idx, "zed", None).iter().map(|h| h.app.id()).collect();
        assert!(!names.contains(&"zellij"), "{names:?}");
        assert!(search(&idx, "zj", None).is_empty());
        assert!(search(&idx, "qxqxqxqx", None).is_empty());
    }

    fn rank(hits: &[Hit], id: &str) -> usize {
        hits.iter().position(|h| h.app.id() == id).unwrap_or(usize::MAX)
    }

    #[test]
    fn several_words_rank_apps_that_match_more_of_them_first() {
        let idx = index();
        let hits = search(&idx, "terminal file manager", None);
        for manager in ["yazi", "joshuto"] {
            assert!(rank(&hits, manager) < rank(&hits, "alacritty"), "{manager}");
        }
        let hits = search(&idx, "gpu terminal ligatures", None);
        for gpu in ["wezterm", "rio"] {
            assert!(rank(&hits, gpu) < rank(&hits, "alacritty"), "{gpu}");
        }
    }

    #[test]
    fn a_program_named_among_other_words_is_what_the_app_replaces() {
        let idx = index();
        let hits = search(&idx, "replace grep", None);
        assert_eq!(hits[0].app.id(), "ripgrep");
        assert_eq!(hits[0].replaces.as_ref().unwrap().0, "grep");
    }

    #[test]
    fn a_whole_program_name_of_several_words_puts_its_replacements_first() {
        let idx = index();
        for q in ["VS Code", "Visual Studio Code"] {
            let hits = search(&idx, q, None);
            let replacing = hits.iter().take_while(|h| h.replaces.is_some()).count();
            assert!(
                replacing > 0 && hits[replacing..].iter().all(|h| h.replaces.is_none()),
                "{q}"
            );
        }
    }

    fn wanted(idx: &Index, q: &str) -> (Vec<String>, Vec<String>) {
        let incumbents = Incumbents::new(idx);
        let vocabulary = Vocabulary::new(&idx.features);
        let apps: Vec<AppWords> = idx.apps.iter().map(|a| AppWords::new(&incumbents, a, None)).collect();
        let w = Wanted::parse(q, &incumbents, &vocabulary, &apps);
        (w.programs.iter().map(|p| p.id.clone()).collect(), w.needs)
    }

    #[test]
    fn a_query_names_programs_and_needs_the_other_words() {
        let idx = index();
        let none: Vec<String> = Vec::new();
        assert_eq!(
            wanted(&idx, "an alternative to grep with a GUI"),
            (vec!["grep".into()], vec!["gui".into()])
        );
        assert_eq!(
            wanted(&idx, "open source VS Code alternative"),
            (vec!["vscode".into()], vec!["open".into(), "source".into()])
        );
        assert_eq!(
            wanted(&idx, "terminal with GPU-rendering, and no tabs"),
            (none.clone(), vec!["terminal".into(), "gpu".into(), "rendering".into()])
        );
        assert_eq!(
            wanted(&idx, "editor without any AI"),
            (none.clone(), vec!["editor".into()])
        );
        assert_eq!(
            wanted(&idx, "editor without vscode"),
            (none.clone(), vec!["editor".into()])
        );
        assert_eq!(
            wanted(&idx, "search and replace"),
            (none.clone(), vec!["search".into(), "replace".into()])
        );
        assert_eq!(wanted(&idx, "sync sync"), (none, vec!["sync".into()]));
    }

    #[test]
    fn a_named_program_puts_what_replaces_it_first() {
        let idx = index();
        let hits = search(&idx, "self hosted postman alternative", None);
        assert_eq!(hits[0].replaces.as_ref().unwrap().0, "Postman");
        assert_eq!(
            search(&idx, "tmux like terminal multiplexer", None)[0].app.id(),
            "zellij"
        );
        let hits = search(&idx, "open source VS Code alternative", None);
        assert_eq!(hits[0].replaces.as_ref().unwrap().0, "VS Code");
        assert!(
            rank(&hits, "zed") < 10 && rank(&hits, "lapce") < 10,
            "{:?}",
            &hits[..10]
        );
    }

    #[test]
    fn asking_to_replace_a_common_word_means_the_program() {
        let idx = index();
        for q in ["git alternative", "alternative to git", "replace git"] {
            assert_eq!(search(&idx, q, None)[0].replaces.as_ref().unwrap().0, "Git", "{q}");
        }
        let hits = search(&idx, "terminal alternative", None);
        let ids: Vec<&str> = hits.iter().take(3).map(|h| h.app.id()).collect();
        assert!(hits[..3].iter().all(|h| h.replaces.is_some()), "{ids:?}");
        assert_eq!(search(&idx, "find files", None)[0].app.id(), "fd");
        let hits = search(&idx, "find and replace", None);
        assert!(
            rank(&hits, "sd") < 4,
            "{:?}",
            hits.iter().take(5).map(|h| h.app.id()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn only_negated_words_still_search_for_them() {
        let idx = index();
        let hits = search(&idx, "no telemetry", None);
        assert_eq!(hits[0].app.id(), "sayglyph");
        assert!(!search(&idx, "without electron", None).is_empty());
    }

    #[test]
    fn punctuation_is_not_another_word() {
        let idx = index();
        let ids = |q: &str| {
            search(&idx, q, None)
                .iter()
                .map(|h| h.app.id().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("grep -"), ids("grep"));
        assert_eq!(ids("tmux ?"), ids("tmux"));
    }

    #[test]
    fn words_matched_apart_keep_whole_name_ties_in_order() {
        let idx = index();
        let order = |q: &str| -> Vec<String> {
            search(&idx, q, None)
                .iter()
                .take_while(|h| h.replaces.is_some())
                .map(|h| h.app.id().to_string())
                .collect()
        };
        assert_eq!(order("VS Code"), order("vscode"));
        assert_eq!(order("Visual Studio Code"), order("vscode"));
        assert!(search(&idx, "a b", None).len() < idx.apps.len());
    }

    #[test]
    fn verb_forms_match() {
        assert!(same_word("benchmarking", "benchmark"));
        assert!(!same_word("string", "str"));
        assert_eq!(search(&index(), "benchmark tool", None)[0].app.id(), "hyperfine");
    }

    #[test]
    fn a_whole_name_stays_on_top_of_words_matched_apart() {
        let mut idx = index();
        let at = idx.apps.iter().position(|a| a.id() == "dua-cli").unwrap();
        idx.apps[at].manifest.name = "Disk Usage Analyzer".into();
        let hits = search(&idx, "disk usage", None);
        assert_eq!(hits[0].app.id(), "dua-cli");
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn plurals_match_their_singular() {
        assert!(same_word("ligatures", "ligature"));
        assert!(same_word("terminal", "terminals"));
        assert!(!same_word("less", "les"));
        assert!(!same_word("news", "new"));
        assert!(!same_word("", "s"));
    }

    #[test]
    fn filters_narrow_by_window_kind_license_and_system() {
        let mut idx = index();
        let all = |f: Filter, idx: &Index| -> Vec<String> {
            search(idx, "", None)
                .iter()
                .filter(|h| f.allows(h.app))
                .map(|h| h.app.id().to_string())
                .collect()
        };
        let total = idx.apps.len();
        let gui = all(
            Filter {
                gui: Some(true),
                ..Filter::default()
            },
            &idx,
        )
        .len();
        let tui = all(
            Filter {
                gui: Some(false),
                ..Filter::default()
            },
            &idx,
        )
        .len();
        assert!(gui > 0 && tui > 0 && gui + tui == total);
        idx.apps[0].manifest.kind = Kind::Library;
        idx.apps[0].meta.license = Some("GPL-3.0".into());
        idx.apps[0].meta.platforms = vec![Os::Linux];
        let id = idx.apps[0].id().to_string();
        let libraries = all(
            Filter {
                kind: Some(Kind::Library),
                ..Filter::default()
            },
            &idx,
        );
        assert!(libraries.contains(&id));
        assert!(
            !all(
                Filter {
                    kind: Some(Kind::Application),
                    ..Filter::default()
                },
                &idx
            )
            .contains(&id)
        );
        assert!(
            all(
                Filter {
                    license: Some(LicenseFamily::Copyleft),
                    ..Filter::default()
                },
                &idx
            )
            .contains(&id)
        );
        assert!(
            !all(
                Filter {
                    license: Some(LicenseFamily::Permissive),
                    ..Filter::default()
                },
                &idx
            )
            .contains(&id)
        );
        assert!(
            !all(
                Filter {
                    os: Some(Os::Windows),
                    ..Filter::default()
                },
                &idx
            )
            .contains(&id)
        );
        assert_eq!(all(Filter::default(), &idx).len(), total);
    }

    #[test]
    fn license_families() {
        assert_eq!(LicenseFamily::of("MIT"), Some(LicenseFamily::Permissive));
        assert_eq!(LicenseFamily::of("Apache-2.0"), Some(LicenseFamily::Permissive));
        assert_eq!(LicenseFamily::of("AGPL-3.0"), Some(LicenseFamily::Copyleft));
        assert_eq!(LicenseFamily::of("MPL-2.0"), Some(LicenseFamily::Copyleft));
        assert_eq!(LicenseFamily::of("NOASSERTION"), None);
    }

    #[test]
    fn a_query_of_only_filler_lists_all() {
        let idx = index();
        assert_eq!(search(&idx, "written in rust", None).len(), idx.apps.len());
        assert!(search(&idx, "without grep", None).len() < idx.apps.len());
    }

    #[test]
    fn empty_query_lists_all() {
        assert_eq!(search(&index(), "", None).len(), index().apps.len());
    }
}

#[cfg(test)]
pub(crate) mod feature_tests {
    use super::*;
    use crate::features::{Claim, Source, parse_features};
    use crate::registry::bundled;

    const FEATURES: &str = r#"
[[feature]]
id = "gpu-rendering"
name = "GPU rendering"
aliases = ["gpu", "gpu accelerated"]

[[feature]]
id = "splits"
name = "Split panes"
aliases = ["splits", "panes"]

[[feature]]
id = "vim-keybindings"
name = "Vim keybindings"
aliases = ["vi mode", "vim mode"]

[[feature]]
id = "terminal-images"
name = "Images in the terminal"
aliases = ["sixel"]

[[feature]]
id = "no-telemetry"
name = "Telemetry-free"
aliases = ["no telemetry"]

[[feature]]
id = "ai-assistant"
name = "AI assistant"
aliases = ["ai"]
"#;

    fn claim(feature: &str, state: State) -> Claim {
        Claim {
            feature: feature.into(),
            state,
            source: Source::Extracted,
            evidence: "https://github.com/example/example/blob/main/README.md".into(),
            quote: Some("It does.".into()),
            checked: None,
            note: None,
            os: Vec::new(),
        }
    }

    /// The bundled index, with a few features and claims for terminals
    /// and editors.
    pub(crate) fn index() -> Index {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        index.features = parse_features(FEATURES, &index.incumbents).unwrap();
        let claims = [
            (
                "alacritty",
                vec![claim("gpu-rendering", State::Yes), claim("splits", State::No)],
            ),
            (
                "wezterm",
                vec![
                    claim("gpu-rendering", State::Yes),
                    claim("splits", State::Yes),
                    claim("terminal-images", State::Yes),
                ],
            ),
            (
                "rio",
                vec![claim("gpu-rendering", State::Yes), claim("splits", State::Partial)],
            ),
            (
                "zed",
                vec![claim("vim-keybindings", State::Yes), claim("no-telemetry", State::No)],
            ),
            ("helix", vec![claim("vim-keybindings", State::Partial)]),
        ];
        for (id, list) in claims {
            let app = index.apps.iter_mut().find(|a| a.id() == id).unwrap();
            app.meta.features = list;
        }
        index
    }

    fn ids(hits: &[Hit]) -> Vec<String> {
        hits.iter().map(|h| h.app.id().to_string()).collect()
    }

    fn rank(hits: &[Hit], id: &str) -> usize {
        hits.iter().position(|h| h.app.id() == id).unwrap_or(usize::MAX)
    }

    fn need(index: &Index, need: &[&str], include_unknown: bool) -> Found<'static> {
        let index: &'static Index = Box::leak(Box::new(index.clone()));
        find(
            index,
            &Query {
                need: need.iter().map(|s| s.to_string()).collect(),
                include_unknown,
                ..Query::default()
            },
        )
    }

    #[test]
    fn a_feature_among_other_words_ranks_apps_known_to_have_it_first() {
        let index = index();
        let hits = search(&index, "terminal with split panes", None);
        assert!(rank(&hits, "wezterm") < rank(&hits, "alacritty"), "{:?}", ids(&hits));
        assert!(rank(&hits, "rio") < rank(&hits, "alacritty"), "{:?}", ids(&hits));
    }

    #[test]
    fn a_feature_named_alone_finds_apps_with_a_claim() {
        let index = index();
        assert_eq!(
            ids(&search(&index, "sixel", None)).first().map(String::as_str),
            Some("wezterm")
        );
        let hits = search(&index, "vi mode", None);
        assert!(rank(&hits, "zed") < rank(&hits, "helix"), "{:?}", ids(&hits));
    }

    #[test]
    fn without_a_claim_an_apps_own_words_can_name_the_feature() {
        let mut index = index();
        for app in &mut index.apps {
            app.meta.features.clear();
        }
        let hits = search(&index, "terminal gpu accelerated", None);
        assert!(rank(&hits, "wezterm") < 3, "{:?}", ids(&hits));
    }

    #[test]
    fn a_feature_to_leave_out_sinks_apps_known_to_have_it() {
        let index = index();
        let hits = search(&index, "terminal without gpu", None);
        let first_without = hits
            .iter()
            .position(|h| state_of(h.app, "gpu-rendering", None).is_none())
            .unwrap();
        for id in ["alacritty", "wezterm", "rio"] {
            assert!(rank(&hits, id) > first_without, "{id}: {:?}", ids(&hits));
        }
    }

    #[test]
    fn a_feature_whose_name_says_no_is_wanted_not_left_out() {
        let index = index();
        let reading = read(&index, "editor no telemetry");
        assert_eq!(reading.features[0].feature.id, "no-telemetry");
        assert!(reading.without.is_empty());
        assert_eq!(reading.other_words, ["editor"]);
        let reading = read(&index, "editor with vi mode, not ai");
        assert_eq!(reading.features[0].feature.id, "vim-keybindings");
        assert_eq!(reading.features[0].words, "vi mode");
        assert_eq!(reading.without[0].feature.id, "ai-assistant");
    }

    #[test]
    fn needed_features_keep_apps_known_to_have_them_fully_first() {
        let index = index();
        let found = need(&index, &["splits"], false);
        assert_eq!(ids(&found.hits), ["wezterm", "rio"]);
        assert_eq!(found.unknown_left_out, index.apps.len() - 3);
    }

    #[test]
    fn unchecked_apps_come_after_the_known_when_asked_for() {
        let index = index();
        let found = need(&index, &["splits"], true);
        assert_eq!(ids(&found.hits[..2]), ["wezterm", "rio"]);
        assert_eq!(rank(&found.hits, "alacritty"), usize::MAX);
        assert_eq!(found.hits.len(), index.apps.len() - 1);
        assert_eq!(found.unknown_left_out, 0);
    }

    #[test]
    fn left_out_features_drop_only_apps_known_to_have_them() {
        let index = index();
        let found = find(
            &index,
            &Query {
                text: "terminal".into(),
                without: vec!["gpu-rendering".into()],
                ..Query::default()
            },
        );
        for id in ["alacritty", "wezterm", "rio"] {
            assert_eq!(rank(&found.hits, id), usize::MAX, "{id}");
        }
        assert!(rank(&found.hits, "zellij") < usize::MAX);
    }

    #[test]
    fn a_claim_for_other_systems_is_unknown_on_this_one() {
        let mut index = index();
        let wez = index.apps.iter_mut().find(|a| a.id() == "wezterm").unwrap();
        wez.meta.features[2].os = vec![Os::Linux];
        let on = |os| {
            find(
                &index,
                &Query {
                    os: Some(os),
                    need: vec!["terminal-images".into()],
                    ..Query::default()
                },
            )
            .hits
            .len()
        };
        assert_eq!(on(Os::Linux), 1);
        assert_eq!(on(Os::Windows), 0);
    }

    #[test]
    fn features_are_named_by_id_name_or_alias() {
        let index = index();
        assert_eq!(
            feature_ids(&index, &["vi mode", "GPU Rendering", "splits", "panes", " "]).unwrap(),
            ["vim-keybindings", "gpu-rendering", "splits"]
        );
        let err = feature_ids(&index, &["gpu rendring"]).unwrap_err();
        assert!(err.contains("gpu-rendering"), "{err}");
    }

    #[test]
    fn apps_no_claim_speaks_of_still_match_the_words_typed_for_a_feature() {
        let mut index = index();
        let before = search(&index, "terminal multiplexer", None).len();
        let plain = Index::parse(bundled().as_bytes()).unwrap();
        assert_eq!(before, search(&plain, "terminal multiplexer", None).len());
        index.features = parse_features(
            "[[feature]]\nid = \"multiplexing\"\nname = \"Multiplexing\"\naliases = [\"terminal multiplexer\"]\n",
            &index.incumbents,
        )
        .unwrap();
        let hits = search(&index, "terminal multiplexer", None);
        assert_eq!(hits.len(), before);
        assert!(rank(&hits, "zellij") < usize::MAX);
    }

    #[test]
    fn a_feature_weighs_as_much_as_the_words_that_named_it() {
        let mut index = index();
        index.features = parse_features(
            "[[feature]]\nid = \"task-runner\"\nname = \"Task runner\"\n",
            &index.incumbents,
        )
        .unwrap();
        let just = index.apps.iter_mut().find(|a| a.id() == "just").unwrap();
        just.meta.features = vec![claim("task-runner", State::Yes)];
        let hits = search(&index, "task runner for the terminal", None);
        assert!(rank(&hits, "just") < rank(&hits, "alacritty"), "{:?}", ids(&hits));
    }

    #[test]
    fn apps_known_to_lack_a_feature_asked_for_sink() {
        let index = index();
        let hits = search(&index, "editor no telemetry", None);
        let zed = rank(&hits, "zed");
        assert!(zed < usize::MAX);
        assert!(rank(&hits, "helix") < zed, "{:?}", ids(&hits));
    }

    #[test]
    fn a_query_that_is_a_program_reads_no_features() {
        let mut index = index();
        index.features = parse_features(
            "[[feature]]\nid = \"tabs\"\nname = \"Tabs\"\naliases = [\"visual tabs\"]\n",
            &index.incumbents,
        )
        .unwrap();
        assert!(read(&index, "visual studio code").features.is_empty());
        assert!(read(&index, "grep").features.is_empty());
        assert_eq!(read(&index, "visual tabs").features[0].feature.id, "tabs");
    }

    #[test]
    fn an_alias_with_skipped_words_is_not_read_from_an_apps_own_words() {
        let mut index = index();
        index.features = parse_features(
            "[[feature]]\nid = \"byok\"\nname = \"Your own AI key\"\naliases = [\"any model\"]\n",
            &index.incumbents,
        )
        .unwrap();
        for app in &mut index.apps {
            app.meta.features.clear();
        }
        let terms = Term::new(&index.features[0], &["byok".to_string()]);
        assert!(terms.forms.iter().all(|f| f != &["model"]), "{:?}", terms.forms);
    }

    #[test]
    fn a_feature_cannot_be_both_needed_and_left_out() {
        let index = index();
        assert_eq!(
            needs(&index, &["gpu"], &["splits"]).unwrap(),
            (vec!["gpu-rendering".to_string()], vec!["splits".to_string()])
        );
        let err = needs(&index, &["gpu"], &["GPU rendering"]).unwrap_err();
        assert!(err.contains("both"), "{err}");
        assert!(
            needs(&index, &["nope"], &[] as &[&str])
                .unwrap_err()
                .starts_with("need: ")
        );
    }

    #[test]
    fn find_keeps_one_category() {
        let index = index();
        let found = find(
            &index,
            &Query {
                category: Some("Terminal".into()),
                need: vec!["gpu-rendering".into()],
                ..Query::default()
            },
        );
        assert!(
            found
                .hits
                .iter()
                .all(|h| h.app.manifest.category.as_deref() == Some("terminal"))
        );
        let terminals = index
            .apps
            .iter()
            .filter(|a| a.manifest.category.as_deref() == Some("terminal"))
            .count();
        assert_eq!(found.unknown_left_out + found.hits.len(), terminals);
    }

    #[test]
    fn the_words_say_which_features_they_leave_out() {
        let index = index();
        let found = find(
            &index,
            &Query {
                text: "terminal without ai".into(),
                ..Query::default()
            },
        );
        assert_eq!(found.read_without[0].id, "ai-assistant");
        assert!(found.read.is_empty());
    }

    #[test]
    fn an_index_without_features_searches_as_before() {
        let plain = Index::parse(bundled().as_bytes()).unwrap();
        let mut with = index();
        for app in &mut with.apps {
            app.meta.features.clear();
        }
        with.features.clear();
        for q in ["terminal with split panes", "gpu", "vi mode", "grep"] {
            assert_eq!(ids(&search(&plain, q, None)), ids(&search(&with, q, None)), "{q}");
        }
    }
}
