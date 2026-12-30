//! Shaped words, to compose text from.
//!
//! User interfaces repeat the same words over and over, while a label as a
//! whole changes often. A font whose rules never look at a space gives a word
//! the same glyphs in every text, so shaping it once is enough.
use super::*;
use rustybuzz::script;
use rustybuzz::ttf_parser::{
    GlyphId, Tag,
    gdef::GlyphClass,
    gpos::ValueRecord,
    gpos::{PairAdjustment, PositioningSubtable},
    gsub::SingleSubstitution,
    gsub::SubstitutionSubtable,
    opentype_layout::{
        ChainedContextLookup, ClassDefinition, ContextLookup, Coverage, LayoutTable, Lookup,
    },
};

/// The items of a table of offsets, where its own iterator would end at the
/// first one that is missing.
macro_rules! items {
    ($table:expr) => {{
        let table = $table;
        (0..table.len()).filter_map(move |index| Some((index, table.get(index)?)))
    }};
}
/// A glyph in the units of its font.
#[derive(Clone, Copy)]
pub(super) struct RunGlyph {
    pub id: u16,
    /// Where its characters start in the shaped text.
    pub cluster: u32,
    pub x_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
}

const MAX_WORDS: usize = 4096;
const MAX_WORD_BYTES: usize = 64;

#[derive(Hash, PartialEq, Eq)]
struct WordKey {
    face: usize,
    script: rustybuzz::Script,
    word: Box<str>,
}
#[derive(Hash)]
struct WordQuery<'a> {
    face: usize,
    script: rustybuzz::Script,
    word: &'a str,
}
impl hashbrown::Equivalent<WordKey> for WordQuery<'_> {
    fn equivalent(&self, key: &WordKey) -> bool {
        self.face == key.face && self.script == key.script && *self.word == *key.word
    }
}
type Words = hashbrown::HashMap<WordKey, Arc<[RunGlyph]>>;
static WORDS: Mutex<Option<Words>> = Mutex::new(None);

/// Where a text can be cut into parts that are shaped apart from each other.
#[derive(Debug)]
pub(super) struct Boundaries {
    /// Glyphs that a rule needs to be applied across a space, sorted.
    partners: Vec<u16>,
    /// The ASCII characters among these.
    ascii: u128,
    /// How many characters away from the space they can be.
    reach: usize,
}

impl Boundaries {
    fn is_partner(&self, face: &rustybuzz::Face<'_>, ch: char) -> bool {
        if ch.is_ascii() {
            return self.ascii >> (ch as u32) & 1 != 0;
        }
        !self.partners.is_empty()
            && (face.glyph_index(ch))
                .is_some_and(|glyph| self.partners.binary_search(&glyph.0).is_ok())
    }

    /// Visit the parts, which are words or the spaces between them. Those next
    /// to a partner stay in one part.
    fn visit<'a>(&self, face: &rustybuzz::Face<'_>, text: &'a str, mut part: impl FnMut(&'a str)) {
        // Places are counted in characters.
        let mut partner: Option<usize> = None;
        let mut start = 0;
        let mut cut = |at: usize| {
            if at > start {
                part(&text[start..at]);
            }
            part(&text[at..at + 1]);
            start = at + 1;
        };
        // Several spaces can wait for what follows them.
        let mut waiting: alloc::collections::VecDeque<(usize, usize)> = Default::default();
        for (count, (at, ch)) in text.char_indices().enumerate() {
            while let Some((from, byte)) = waiting.front().copied()
                && count - from > self.reach
            {
                cut(byte);
                waiting.pop_front();
            }
            if self.is_partner(face, ch) {
                partner = Some(count);
                waiting.clear();
            }
            if ch == ' ' && partner.is_none_or(|last| count - last > self.reach) {
                if self.partners.is_empty() {
                    cut(at);
                } else {
                    waiting.push_back((count, at));
                }
            }
        }
        for (_, byte) in waiting {
            cut(byte);
        }
        if start < text.len() {
            part(&text[start..]);
        }
    }
}

/// Pass the glyphs of each part of `text`, shaped by `shape` if they are not
/// known yet. Returns `false`, before passing any, if the text needs to be
/// shaped as a whole.
pub(super) fn visit(
    id: usize,
    face: &rustybuzz::Face<'_>,
    boundaries: &Boundaries,
    text: &str,
    script: rustybuzz::Script,
    mut shape: impl FnMut(&str) -> Vec<RunGlyph>,
    mut pass: impl FnMut(&str, &[RunGlyph]),
) -> bool {
    // Others have shapers with rules of their own.
    const SIMPLE: [rustybuzz::Script; 8] = [
        script::UNKNOWN,
        script::COMMON,
        script::LATIN,
        script::GREEK,
        script::CYRILLIC,
        script::HAN,
        script::HIRAGANA,
        script::KATAKANA,
    ];
    if !SIMPLE.contains(&script) {
        return false;
    }
    if !text.is_ascii() {
        use unicode_segmentation::UnicodeSegmentation;
        // Rules skip combining marks, and a fraction slash turns the digits
        // around it into other forms.
        if text.contains('\u{2044}') || text.graphemes(true).count() != text.chars().count() {
            return false;
        }
    }
    let mut parts = Vec::new();
    boundaries.visit(face, text, |part| parts.push((part, None)));
    if parts.iter().any(|(part, _)| part.len() > MAX_WORD_BYTES) {
        return false;
    }
    let mut cache = WORDS.lock();
    let words = cache.get_or_insert_with(Words::new);
    for (word, found) in &mut parts {
        let query = WordQuery {
            face: id,
            script,
            word,
        };
        let glyphs = match words.get(&query) {
            Some(glyphs) => Arc::clone(glyphs),
            None => {
                let glyphs: Arc<[RunGlyph]> = shape(word).into();
                if words.len() == MAX_WORDS {
                    words.clear();
                }
                let key = WordKey {
                    face: id,
                    script,
                    word: (*word).into(),
                };
                words.insert(key, Arc::clone(&glyphs));
                glyphs
            }
        };
        *found = Some(glyphs);
    }
    drop(cache);
    for (word, glyphs) in &parts {
        pass(word, glyphs.as_deref().unwrap_or_default());
    }
    true
}

/// Features that are on without asking for them.
const DEFAULT_FEATURES: [&[u8; 4]; 21] = [
    b"abvm", b"blwm", b"ccmp", b"locl", b"mark", b"mkmk", b"rlig", b"calt", b"clig", b"curs",
    b"dist", b"kern", b"liga", b"rclt", b"rvrn", b"ltra", b"ltrm", b"Harf", b"HARF", b"Buzz",
    b"BUZZ",
];

/// Find where the rules of a font allow to cut texts, or `None` if it is
/// better not to cut any.
///
/// A rule that looks at glyphs on both sides of a space looks at the space,
/// too. It can only be applied if each of the other places it looks at has one
/// of its glyphs. Those of the place with the fewest are the partners.
pub(super) fn boundaries(face: &rustybuzz::Face<'_>) -> Option<Boundaries> {
    let tables = face.tables();
    if tables.morx.is_some() || tables.kerx.is_some() {
        return None;
    }
    let mut rules = Rules {
        space: face.glyph_index(' ')?,
        partners: Default::default(),
        reach: 0,
        longest: 1,
    };
    let is_base =
        (tables.gdef).is_some_and(|gdef| gdef.glyph_class(rules.space) == Some(GlyphClass::Base));
    // A rule that skips the space says nothing about it.
    let skips = |lookup: &Lookup<'_>| is_base && lookup.flags.ignore_base_glyphs();
    let glyphs = face.number_of_glyphs();
    for table in (tables.kern).into_iter().flat_map(|kern| kern.subtables) {
        if table.has_state_machine || table.variable || glyphs > 10_000 {
            return None;
        }
        let kerned = |a, b| table.glyphs_kerning(a, b).is_some_and(|value| value != 0);
        for other in (0..glyphs).map(GlyphId) {
            if kerned(rules.space, other) || kerned(other, rules.space) {
                rules.pair(other)?;
            }
        }
    }
    if let Some(table) = tables.gpos {
        for index in lookups(&table, nested_positions)? {
            let lookup = table.lookups.get(index)?;
            for i in 0..lookup.subtables.len() {
                let subtable = lookup.subtables.get(i)?;
                // Marks skip everything else by design, but texts with marks
                // are not cut.
                let is_alone = matches!(
                    subtable,
                    PositioningSubtable::Single(_)
                        | PositioningSubtable::MarkToBase(_)
                        | PositioningSubtable::MarkToLigature(_)
                        | PositioningSubtable::MarkToMark(_)
                );
                if skips(&lookup) && !is_alone {
                    return None;
                }
                rules.positions(&subtable, glyphs)?;
            }
        }
    }
    if let Some(table) = tables.gsub {
        let mut subtables = Vec::new();
        for index in lookups(&table, nested_substitutions)? {
            let lookup = table.lookups.get(index)?;
            if skips(&lookup) {
                return None;
            }
            for i in 0..lookup.subtables.len() {
                subtables.push(lookup.subtables.get::<SubstitutionSubtable<'_>>(i)?);
            }
        }
        for subtable in &subtables {
            rules.substitutions(subtable)?;
        }
        rules.add_sources(&subtables)?;
    }
    if rules.partners.contains(&rules.space.0) {
        return None;
    }
    let mut boundaries = Boundaries {
        partners: rules.partners.into_iter().collect(),
        ascii: 0,
        // Each glyph between them can be a ligature.
        reach: rules.reach * rules.longest,
    };
    for code in 0..128u8 {
        let glyph = face.glyph_index(char::from(code));
        if glyph.is_some_and(|glyph| boundaries.partners.binary_search(&glyph.0).is_ok()) {
            boundaries.ascii |= 1 << code;
        }
    }
    Some(boundaries)
}

/// The glyphs that fit in one place of a rule.
enum Place<'a> {
    Glyph(GlyphId),
    Covered(Coverage<'a>),
    /// Those of a class, only if they are covered.
    Class(u16, ClassDefinition<'a>, Option<Coverage<'a>>),
}

impl Place<'_> {
    fn fits(&self, glyph: GlyphId) -> bool {
        match self {
            Self::Glyph(other) => *other == glyph,
            Self::Covered(coverage) => coverage.contains(glyph),
            Self::Class(class, classes, coverage) => {
                classes.get(glyph) == *class
                    && coverage.is_none_or(|coverage| coverage.contains(glyph))
            }
        }
    }

    /// All glyphs that fit, or `None` if they are not listed.
    fn glyphs(&self) -> Option<Vec<u16>> {
        let covered = |coverage: &Coverage<'_>| -> Vec<u16> {
            match coverage {
                Coverage::Format1 { glyphs } => glyphs.into_iter().map(|glyph| glyph.0).collect(),
                Coverage::Format2 { records } => (records.into_iter())
                    .flat_map(|range| range.start.0..=range.end.0)
                    .collect(),
            }
        };
        match self {
            Self::Glyph(glyph) => Some(alloc::vec![glyph.0]),
            Self::Covered(coverage) => Some(covered(coverage)),
            Self::Class(class, classes, Some(coverage)) => {
                let mut glyphs = covered(coverage);
                glyphs.retain(|glyph| classes.get(GlyphId(*glyph)) == *class);
                Some(glyphs)
            }
            // All that the font gives no other class.
            Self::Class(0, _, None) => None,
            Self::Class(class, classes, None) => Some(match classes {
                ClassDefinition::Format1 { start, classes } => (start.0..)
                    .zip(*classes)
                    .filter(|(_, other)| other == class)
                    .map(|(glyph, _)| glyph)
                    .collect(),
                ClassDefinition::Format2 { records } => (records.into_iter())
                    .filter(|range| range.value == *class)
                    .flat_map(|range| range.start.0..=range.end.0)
                    .collect(),
                ClassDefinition::Empty => Vec::new(),
            }),
        }
    }
}

struct Rules {
    space: GlyphId,
    partners: alloc::collections::BTreeSet<u16>,
    /// How far apart glyphs that a rule looks at can be.
    reach: usize,
    /// The most glyphs that become a single one.
    longest: usize,
}

impl Rules {
    /// The rule needs a glyph for each of the places. Each function here
    /// returns `None` if texts cannot be cut at all.
    fn rule(&mut self, places: &[Place<'_>]) -> Option<()> {
        if !places.iter().any(|place| place.fits(self.space)) {
            return Some(());
        }
        let fewest = (places.iter())
            .filter(|place| !place.fits(self.space))
            .filter_map(Place::glyphs)
            .min_by_key(Vec::len)?;
        self.partners.extend(fewest);
        self.reach = self.reach.max(places.len() - 1);
        Some(())
    }

    fn pair(&mut self, other: GlyphId) -> Option<()> {
        self.rule(&[Place::Glyph(self.space), Place::Glyph(other)])
    }

    fn substitutions(&mut self, table: &SubstitutionSubtable<'_>) -> Option<()> {
        match table {
            SubstitutionSubtable::Ligature(table) => {
                let firsts = Place::Covered(table.coverage).glyphs()?;
                for (index, set) in items!(table.ligature_sets) {
                    let Some(first) = firsts.get(index as usize).copied() else {
                        break;
                    };
                    for (_, ligature) in items!(set) {
                        let first = core::iter::once(GlyphId(first));
                        let places = first
                            .chain(ligature.components)
                            .map(Place::Glyph)
                            .collect::<Vec<_>>();
                        self.longest = self.longest.max(places.len());
                        self.rule(&places)?;
                    }
                }
                Some(())
            }
            SubstitutionSubtable::Context(context) => self.context(context),
            SubstitutionSubtable::ChainContext(context) => self.chain(context),
            SubstitutionSubtable::ReverseChainSingle(table) => {
                let places = core::iter::once(table.coverage)
                    .chain(table.backtrack_coverages)
                    .chain(table.lookahead_coverages)
                    .map(Place::Covered)
                    .collect::<Vec<_>>();
                self.rule(&places)
            }
            // Turning the space into something else would escape the rest.
            SubstitutionSubtable::Single(_)
            | SubstitutionSubtable::Multiple(_)
            | SubstitutionSubtable::Alternate(_) => {
                (!table.coverage().contains(self.space)).then_some(())
            }
        }
    }

    /// Add the glyphs that other rules turn into partners.
    fn add_sources(&mut self, tables: &[SubstitutionSubtable<'_>]) -> Option<()> {
        if self.partners.is_empty() {
            return Some(());
        }
        // Long chains of rules are not worth it.
        for _ in 0..8 {
            let before = self.partners.len();
            for table in tables {
                let sources = Place::Covered(table.coverage()).glyphs()?;
                for (index, source) in (0..).zip(sources) {
                    if self.partners.contains(&source) {
                        continue;
                    }
                    let is_partner = |glyph: GlyphId| self.partners.contains(&glyph.0);
                    let becomes = match table {
                        SubstitutionSubtable::Single(SingleSubstitution::Format1 {
                            delta, ..
                        }) => is_partner(GlyphId(source.wrapping_add_signed(*delta))),
                        SubstitutionSubtable::Single(SingleSubstitution::Format2 {
                            substitutes,
                            ..
                        }) => substitutes.get(index).is_some_and(is_partner),
                        SubstitutionSubtable::Multiple(table) => (table.sequences.get(index))
                            .is_some_and(|set| set.substitutes.into_iter().any(is_partner)),
                        SubstitutionSubtable::Alternate(table) => (table.alternate_sets.get(index))
                            .is_some_and(|set| set.alternates.into_iter().any(is_partner)),
                        SubstitutionSubtable::Ligature(table) => (table.ligature_sets.get(index))
                            .is_some_and(|set| items!(set).any(|(_, l)| is_partner(l.glyph))),
                        SubstitutionSubtable::ReverseChainSingle(table) => {
                            table.substitutes.get(index).is_some_and(is_partner)
                        }
                        // Their nested rules are among the tables.
                        SubstitutionSubtable::Context(_)
                        | SubstitutionSubtable::ChainContext(_) => false,
                    };
                    if becomes {
                        self.partners.insert(source);
                    }
                }
            }
            if self.partners.len() == before {
                return Some(());
            }
        }
        None
    }

    fn positions(&mut self, table: &PositioningSubtable<'_>, glyphs: u16) -> Option<()> {
        match table {
            PositioningSubtable::Pair(PairAdjustment::Format1 { coverage, sets }) => {
                let firsts = Place::Covered(*coverage).glyphs()?;
                for (index, first) in (0..).zip(firsts) {
                    let Some(set) = sets.get(index) else {
                        continue;
                    };
                    let first = GlyphId(first);
                    let moves = |second| {
                        set.get(second)
                            .is_some_and(|(a, b)| is_moving(&a) || is_moving(&b))
                    };
                    if first == self.space {
                        for second in (0..glyphs).map(GlyphId) {
                            if moves(second) {
                                self.pair(second)?;
                            }
                        }
                    } else if moves(self.space) {
                        self.pair(first)?;
                    }
                }
                Some(())
            }
            PositioningSubtable::Pair(PairAdjustment::Format2 {
                coverage,
                classes: (first, second),
                matrix,
            }) => {
                let moves = |classes| {
                    matrix
                        .get(classes)
                        .map(|(a, b)| is_moving(&a) || is_moving(&b))
                };
                let space = self.space;
                let mut row = |classes: &dyn Fn(u16) -> (u16, u16)| {
                    for class in 0..=u16::MAX {
                        let classes = classes(class);
                        let Some(moves) = moves(classes) else {
                            break;
                        };
                        if moves {
                            self.rule(&[
                                Place::Class(classes.0, *first, Some(*coverage)),
                                Place::Class(classes.1, *second, None),
                            ])?;
                        }
                    }
                    Some(())
                };
                if coverage.contains(space) {
                    row(&|class| (first.get(space), class))?;
                }
                row(&|class| (class, second.get(space)))
            }
            PositioningSubtable::Cursive(table) => {
                (!table.coverage.contains(self.space)).then_some(())
            }
            PositioningSubtable::Context(context) => self.context(context),
            PositioningSubtable::ChainContext(context) => self.chain(context),
            // This moves the glyph itself, whatever is next to it.
            PositioningSubtable::Single(_)
            // Texts with marks are not cut.
            | PositioningSubtable::MarkToBase(_)
            | PositioningSubtable::MarkToLigature(_)
            | PositioningSubtable::MarkToMark(_) => Some(()),
        }
    }

    fn context(&mut self, context: &ContextLookup<'_>) -> Option<()> {
        match context {
            ContextLookup::Format1 { coverage, sets } => {
                let firsts = Place::Covered(*coverage).glyphs()?;
                for (index, set) in items!(*sets) {
                    let Some(first) = firsts.get(index as usize).copied() else {
                        break;
                    };
                    for (_, rule) in items!(set) {
                        let input = rule.input.into_iter().map(GlyphId);
                        let places = core::iter::once(GlyphId(first))
                            .chain(input)
                            .map(Place::Glyph)
                            .collect::<Vec<_>>();
                        self.rule(&places)?;
                    }
                }
                Some(())
            }
            ContextLookup::Format2 {
                coverage,
                classes,
                sets,
            } => {
                for (class, set) in items!(*sets) {
                    for (_, rule) in items!(set) {
                        let input = rule.input.into_iter();
                        let places =
                            core::iter::once(Place::Class(class, *classes, Some(*coverage)))
                                .chain(input.map(|class| Place::Class(class, *classes, None)))
                                .collect::<Vec<_>>();
                        self.rule(&places)?;
                    }
                }
                Some(())
            }
            ContextLookup::Format3 {
                coverage,
                coverages,
                ..
            } => {
                let places = core::iter::once(*coverage)
                    .chain(*coverages)
                    .map(Place::Covered)
                    .collect::<Vec<_>>();
                self.rule(&places)
            }
        }
    }

    fn chain(&mut self, context: &ChainedContextLookup<'_>) -> Option<()> {
        match context {
            ChainedContextLookup::Format1 { coverage, sets } => {
                let firsts = Place::Covered(*coverage).glyphs()?;
                for (index, set) in items!(*sets) {
                    let Some(first) = firsts.get(index as usize).copied() else {
                        break;
                    };
                    for (_, rule) in items!(set) {
                        let others = (rule.backtrack.into_iter())
                            .chain(rule.input)
                            .chain(rule.lookahead);
                        let places = core::iter::once(first)
                            .chain(others)
                            .map(|glyph| Place::Glyph(GlyphId(glyph)))
                            .collect::<Vec<_>>();
                        self.rule(&places)?;
                    }
                }
                Some(())
            }
            ChainedContextLookup::Format2 {
                coverage,
                backtrack_classes,
                input_classes,
                lookahead_classes,
                sets,
            } => {
                for (class, set) in items!(*sets) {
                    for (_, rule) in items!(set) {
                        let first = Place::Class(class, *input_classes, Some(*coverage));
                        let places = core::iter::once(first)
                            .chain(
                                (rule.backtrack.into_iter())
                                    .map(|class| Place::Class(class, *backtrack_classes, None)),
                            )
                            .chain(
                                (rule.input.into_iter())
                                    .map(|class| Place::Class(class, *input_classes, None)),
                            )
                            .chain(
                                (rule.lookahead.into_iter())
                                    .map(|class| Place::Class(class, *lookahead_classes, None)),
                            )
                            .collect::<Vec<_>>();
                        self.rule(&places)?;
                    }
                }
                Some(())
            }
            ChainedContextLookup::Format3 {
                coverage,
                backtrack_coverages,
                input_coverages,
                lookahead_coverages,
                ..
            } => {
                let places = core::iter::once(*coverage)
                    .chain(*backtrack_coverages)
                    .chain(*input_coverages)
                    .chain(*lookahead_coverages)
                    .map(Place::Covered)
                    .collect::<Vec<_>>();
                self.rule(&places)
            }
        }
    }
}

fn is_moving(value: &ValueRecord<'_>) -> bool {
    let moves = [
        value.x_placement,
        value.y_placement,
        value.x_advance,
        value.y_advance,
    ];
    moves != [0; 4]
        || value.x_placement_device.is_some()
        || value.y_placement_device.is_some()
        || value.x_advance_device.is_some()
        || value.y_advance_device.is_some()
}

/// The lookups that text can get to without asking for a feature.
fn lookups(
    table: &LayoutTable<'_>,
    nested: impl Fn(&Lookup<'_>, &mut Vec<u16>) -> Option<()>,
) -> Option<Vec<u16>> {
    if table.variations.is_some() {
        return Some((0..table.lookups.len()).collect());
    }
    let mut required = Vec::new();
    for script in table.scripts {
        let languages = script.languages.into_iter();
        for language in script.default_language.into_iter().chain(languages) {
            required.extend(language.required_feature);
        }
    }
    let mut found = Vec::new();
    for (index, feature) in table.features.into_iter().enumerate() {
        let is_default = DEFAULT_FEATURES
            .iter()
            .any(|tag| Tag::from_bytes(tag) == feature.tag);
        if is_default || required.contains(&(index as u16)) {
            found.extend(feature.lookup_indices);
        }
    }
    let mut seen = alloc::vec![false; table.lookups.len() as usize];
    let mut next = 0;
    let mut result = Vec::new();
    while let Some(index) = found.get(next).copied() {
        next += 1;
        let Some(seen) = seen.get_mut(index as usize) else {
            continue;
        };
        if !core::mem::replace(seen, true) {
            result.push(index);
            nested(&table.lookups.get(index)?, &mut found)?;
        }
    }
    Some(result)
}

fn nested_substitutions(lookup: &Lookup<'_>, found: &mut Vec<u16>) -> Option<()> {
    for i in 0..lookup.subtables.len() {
        match lookup.subtables.get::<SubstitutionSubtable<'_>>(i)? {
            SubstitutionSubtable::Context(context) => nested_in_context(&context, found),
            SubstitutionSubtable::ChainContext(context) => nested_in_chain(&context, found),
            _ => {}
        }
    }
    Some(())
}

fn nested_positions(lookup: &Lookup<'_>, found: &mut Vec<u16>) -> Option<()> {
    for i in 0..lookup.subtables.len() {
        match lookup.subtables.get::<PositioningSubtable<'_>>(i)? {
            PositioningSubtable::Context(context) => nested_in_context(&context, found),
            PositioningSubtable::ChainContext(context) => nested_in_chain(&context, found),
            _ => {}
        }
    }
    Some(())
}

fn nested_in_context(context: &ContextLookup<'_>, found: &mut Vec<u16>) {
    match context {
        ContextLookup::Format1 { sets, .. } | ContextLookup::Format2 { sets, .. } => {
            for (_, rule) in items!(*sets).flat_map(|(_, set)| items!(set)) {
                found.extend(
                    rule.lookups
                        .into_iter()
                        .map(|record| record.lookup_list_index),
                );
            }
        }
        ContextLookup::Format3 { lookups, .. } => {
            found.extend(lookups.into_iter().map(|record| record.lookup_list_index));
        }
    }
}

fn nested_in_chain(context: &ChainedContextLookup<'_>, found: &mut Vec<u16>) {
    match context {
        ChainedContextLookup::Format1 { sets, .. } | ChainedContextLookup::Format2 { sets, .. } => {
            for (_, rule) in items!(*sets).flat_map(|(_, set)| items!(set)) {
                found.extend(
                    rule.lookups
                        .into_iter()
                        .map(|record| record.lookup_list_index),
                );
            }
        }
        ChainedContextLookup::Format3 { lookups, .. } => {
            found.extend(lookups.into_iter().map(|record| record.lookup_list_index));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_next_to_partners_stay_together() {
        let font = super::super::FontStack::new(include_bytes!("../testing/fonts/shaping.ttf"));
        let font = font.unwrap();
        let face = font.primary.shaping_face();
        let parts = |partners: &[char], reach, text: &'static str| {
            let boundaries = Boundaries {
                partners: alloc::vec![u16::MAX; partners.len()],
                ascii: partners.iter().fold(0, |set, ch| set | 1 << *ch as u32),
                reach,
            };
            let mut parts = Vec::new();
            boundaries.visit(face, text, |part| parts.push(part));
            assert_eq!(parts.concat(), text);
            parts
        };
        assert_eq!(parts(&[], 0, "a bc"), ["a", " ", "bc"]);
        assert_eq!(parts(&[], 0, "  a "), [" ", " ", "a", " "]);
        assert_eq!(parts(&[], 0, "word"), ["word"]);
        assert!(parts(&[], 0, "").is_empty());
        assert_eq!(
            parts(&['T'], 1, "a b To c dT e f"),
            ["a", " ", "b To", " ", "c", " ", "dT e", " ", "f"]
        );
        assert_eq!(parts(&['x'], 2, "a bx cd  e"), ["a bx cd", " ", " ", "e"]);
        assert_eq!(parts(&['x'], 2, "ab cdx"), ["ab", " ", "cdx"]);
    }
}
