//! Platform-aware discovery of fonts used by the default UI font stack.

use ab_glyph::{Font, FontRef};
#[cfg(target_os = "scarlet")]
use alloc::sync::Arc;
use alloc::vec::Vec;
#[cfg(target_os = "scarlet")]
use std::path::Path;
use std::path::PathBuf;

use fontique::{
    Attributes, Blob, Collection, CollectionOptions, FallbackKey, FamilyId, FontStyle, FontWeight,
    FontWidth, GenericFamily, QueryStatus, Script, SourceCache,
};
use unicode_script::UnicodeScript;

/// An installed font: its family and its place in it.
pub(super) type FontSource = (FamilyId, usize);

/// Font data selected for a character, shared with the font library.
pub(super) struct DiscoveredFont {
    pub(super) data: Blob<u8>,
    pub(super) index: u32,
    pub(super) source: FontSource,
    pub(super) is_bold: bool,
    pub(super) is_italic: bool,
}

/// Font database used to add default-stack fallbacks only when they are needed.
#[derive(Clone)]
pub(super) struct FontDiscovery {
    collection: Collection,
    source_cache: SourceCache,
    loaded_faces: Vec<(FamilyId, usize)>,
    unresolved_chars: Vec<char>,
}

impl FontDiscovery {
    /// Discover the fonts exposed by the current platform.
    pub(super) fn new() -> Self {
        let mut collection = platform_collection();
        let configured_paths = configured_font_paths();

        #[cfg(not(target_os = "scarlet"))]
        collection.load_fonts_from_paths(&configured_paths);

        #[cfg(target_os = "scarlet")]
        {
            for path in configured_paths {
                register_font_path(&mut collection, &path, 0);
            }
            register_scarlet_generic_families(&mut collection);
        }

        Self {
            collection,
            source_cache: SourceCache::default(),
            loaded_faces: Vec::new(),
            unresolved_chars: Vec::new(),
        }
    }

    pub(super) fn font_for_family(&mut self, family: &str) -> Option<DiscoveredFont> {
        let id = self.collection.family_id(family)?;
        let mut query = self.collection.query(&mut self.source_cache);
        query.set_families([id]);
        let mut selected = None;
        query.matches_with(|font| {
            if !has_drawable_glyph(font.blob.as_ref(), font.index, 'M') {
                return QueryStatus::Continue;
            }
            selected = Some(DiscoveredFont {
                data: font.blob.clone(),
                index: font.index,
                source: font.family,
                is_bold: false,
                is_italic: false,
            });
            QueryStatus::Stop
        });
        selected
    }

    /// The face of a family closest to a weight and style, or of the system's
    /// monospaced font. `None` if that is `source` itself.
    pub(super) fn font_for_variant(
        &mut self,
        source: Option<FontSource>,
        weight: u16,
        italic: bool,
    ) -> Option<DiscoveredFont> {
        // Scarlet does not say which of its families are monospaced.
        #[cfg(target_os = "scarlet")]
        let monospaced = ["JetBrainsMono Nerd Font Mono", "JetBrainsMono NFM"]
            .into_iter()
            .find_map(|name| self.collection.family_id(name));
        #[cfg(not(target_os = "scarlet"))]
        let monospaced = None;
        let mut query = self.collection.query(&mut self.source_cache);
        match (source, monospaced) {
            (Some((family, _)), _) | (None, Some(family)) => query.set_families([family]),
            (None, None) => query.set_families([GenericFamily::Monospace]),
        }
        query.set_attributes(Attributes::new(
            FontWidth::NORMAL,
            if italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            FontWeight::new(weight as f32),
        ));
        let mut selected = None;
        query.matches_with(|font| {
            if Some(font.family) == source {
                return QueryStatus::Stop;
            }
            if source.is_none() && !has_drawable_glyph(font.blob.as_ref(), font.index, 'M') {
                return QueryStatus::Continue;
            }
            selected = Some((font.family, font.blob.clone(), font.index));
            QueryStatus::Stop
        });
        drop(query);
        let (source, data, index) = selected?;
        // Outlines are drawn without variations, so what counts is the face
        // as it is, not what its axes could make of it.
        let family = self.collection.family(source.0)?;
        let info = family.fonts().get(source.1)?;
        Some(DiscoveredFont {
            data,
            index,
            source,
            is_bold: info.weight().value() >= 600.0,
            is_italic: info.style() != FontStyle::Normal,
        })
    }

    /// Select a font face that contains `ch`.
    pub(super) fn font_for_char(&mut self, ch: char) -> Option<DiscoveredFont> {
        if self.unresolved_chars.contains(&ch) {
            return None;
        }

        let script_name = ch.script().short_name().as_bytes();
        let script = Script::from_bytes(script_name.try_into().ok()?);
        let loaded_faces = &self.loaded_faces;
        let mut selected = None;
        {
            let mut query = self.collection.query(&mut self.source_cache);
            query.set_families([
                GenericFamily::SystemUi,
                GenericFamily::SansSerif,
                GenericFamily::Serif,
                GenericFamily::Monospace,
                GenericFamily::Emoji,
                GenericFamily::Math,
            ]);
            query.set_fallbacks(FallbackKey::new(script, None));
            query.matches_with(|font| {
                if loaded_faces.contains(&font.family)
                    || !font
                        .charmap()
                        .is_some_and(|charmap| charmap.map(ch).is_some())
                    || !has_drawable_glyph(font.blob.as_ref(), font.index, ch)
                {
                    return QueryStatus::Continue;
                }
                selected = Some((font.family, font.blob.clone(), font.index));
                QueryStatus::Stop
            });
        }

        let Some((source, data, index)) = selected else {
            self.unresolved_chars.push(ch);
            return None;
        };
        self.loaded_faces.push(source);
        Some(DiscoveredFont {
            data,
            index,
            source,
            is_bold: false,
            is_italic: false,
        })
    }
}

// The current renderer consumes vector outlines. A cmap hit in a bitmap/color-
// only face is not usable coverage and would otherwise silently paint nothing.
// Check once during discovery, rather than parsing outlines on every measure.
fn has_drawable_glyph(bytes: &[u8], index: u32, ch: char) -> bool {
    let Ok(font) = FontRef::try_from_slice_and_index(bytes, index) else {
        return false;
    };
    let glyph = font.glyph_id(ch);
    glyph.0 != 0 && (ch.is_whitespace() || font.outline(glyph).is_some())
}

#[cfg(test)]
mod outline_coverage_tests {
    use super::has_drawable_glyph;

    #[test]
    fn cmap_coverage_without_a_supported_outline_is_not_a_drawable_fallback() {
        let blank = include_bytes!("../testing/fonts/metrics-blank.ttf");
        let outline = include_bytes!("../testing/fonts/metrics-primary.ttf");
        assert!(!has_drawable_glyph(blank, 0, 'A'));
        assert!(has_drawable_glyph(outline, 0, 'A'));
        assert!(has_drawable_glyph(blank, 0, ' '));
        assert!(!has_drawable_glyph(outline, 0, '⏻'));
    }
}

#[cfg(not(target_os = "scarlet"))]
fn platform_collection() -> Collection {
    Collection::new(CollectionOptions::default())
}

#[cfg(target_os = "scarlet")]
fn platform_collection() -> Collection {
    Collection::new(CollectionOptions {
        shared: false,
        system_fonts: false,
    })
}

fn configured_font_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::env::var_os("SCARLET_UI_FONT_PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();

    #[cfg(target_os = "scarlet")]
    paths.push(PathBuf::from("/share/fonts"));

    paths.sort_unstable();
    paths.dedup();
    paths
}

#[cfg(target_os = "scarlet")]
fn register_font_path(collection: &mut Collection, path: &Path, depth: u8) {
    const MAX_DEPTH: u8 = 16;

    if depth > MAX_DEPTH {
        return;
    }
    let Ok(metadata) = path.metadata() else {
        return;
    };
    if metadata.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        children.sort_unstable();
        for child in children {
            register_font_path(collection, &child, depth.saturating_add(1));
        }
        return;
    }
    if !is_font_path(path) {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    collection.register_fonts(Blob::new(Arc::new(bytes) as _), None);
}

#[cfg(target_os = "scarlet")]
fn is_font_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "ttf" | "ttc" | "otf" | "otc"
            )
        })
}

/// Inter has no Japanese, which comes from Noto Sans. M PLUS 1 is what older
/// images have.
#[cfg(target_os = "scarlet")]
const SCARLET_UI_FAMILIES: [&str; 3] = ["Inter", "Noto Sans CJK JP", "M PLUS 1"];

#[cfg(target_os = "scarlet")]
fn register_scarlet_generic_families(collection: &mut Collection) {
    let family_names: Vec<_> = collection.family_names().map(str::to_owned).collect();
    let family_ids: Vec<_> = family_names
        .iter()
        .filter_map(|name| collection.family_id(name))
        .collect();
    for generic in [
        GenericFamily::SystemUi,
        GenericFamily::SansSerif,
        GenericFamily::Serif,
        GenericFamily::Monospace,
        GenericFamily::Emoji,
        GenericFamily::Math,
    ] {
        // Scarlet's UI fonts come first, whatever discovery finds before them.
        let preferred: Vec<_> = match generic {
            GenericFamily::SystemUi | GenericFamily::SansSerif => SCARLET_UI_FAMILIES
                .iter()
                .filter_map(|name| collection.family_id(name))
                .collect(),
            _ => Vec::new(),
        };
        let others = family_ids
            .iter()
            .copied()
            .filter(|family| !preferred.contains(family));
        collection.append_generic_families(
            generic,
            preferred.iter().copied().chain(others),
        );
    }
}

#[cfg(all(test, unix, not(target_os = "scarlet")))]
mod mapped_font_tests {
    use ab_glyph::Font as _;

    use super::super::{FontStack, FontVariant, discovered_font_ref, next_font_stack_id};
    use super::*;

    /// A copy of a fixture in a directory of its own, removed at the end.
    struct Installed(PathBuf);
    impl Installed {
        fn new(name: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("scarlet-ui-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&directory).unwrap();
            let bytes = include_bytes!("../testing/fonts/metrics-primary.ttf");
            std::fs::write(directory.join("font.ttf"), bytes).unwrap();
            Self(directory)
        }
        fn file(&self) -> PathBuf {
            self.0.join("font.ttf")
        }
        /// Discovery that knows this font alone.
        fn discovery(&self) -> FontDiscovery {
            let mut collection = Collection::new(CollectionOptions {
                shared: false,
                system_fonts: false,
            });
            collection.load_fonts_from_paths([self.file()]);
            let family = collection.family_id("metrics-primary").unwrap();
            collection.append_generic_families(GenericFamily::SansSerif, [family].into_iter());
            FontDiscovery {
                collection,
                source_cache: SourceCache::default(),
                loaded_faces: Vec::new(),
                unresolved_chars: Vec::new(),
            }
        }
    }
    impl Drop for Installed {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn stack(font: DiscoveredFont) -> FontStack {
        FontStack {
            primary: discovered_font_ref(font).unwrap(),
            fallbacks: Vec::new(),
            variant: FontVariant::default(),
            cache_id: next_font_stack_id(),
        }
    }

    #[test]
    fn a_font_that_is_found_is_used_where_it_is_mapped() {
        let installed = Installed::new("mapped");
        let mut discovery = installed.discovery();
        // Discovery has the file mapped once, whatever a font is found for.
        let found = discovery.font_for_char('A').unwrap();
        let address = found.data.as_ref().as_ptr();
        let map = found.data.downgrade();
        // As if another face of the family asked for the closest one.
        let other = Some((found.source.0, found.source.1 + 1));
        let by_char = stack(found);
        let variant = stack(discovery.font_for_variant(other, 400, false).unwrap());
        for stack in [&by_char, &variant] {
            assert_eq!(stack.primary.font_data().as_ptr(), address);
        }
        drop((discovery, by_char));
        assert!(map.upgrade().is_some());
        drop(variant);
        assert!(map.upgrade().is_none());
    }

    #[test]
    fn a_font_that_is_replaced_or_removed_is_drawn_as_it_was() {
        let installed = Installed::new("replaced");
        let bytes = include_bytes!("../testing/fonts/metrics-primary.ttf");
        let expected = FontStack::new(bytes).unwrap();
        let draw = |stack: &FontStack, text| {
            super::super::rasterize_text_with_font_stack(text, 20., 1000, stack)
                .into_iter()
                .map(|glyph| (glyph.x, glyph.y, glyph.mask))
                .collect::<Vec<_>>()
        };
        let stack = stack(installed.discovery().font_for_char('A').unwrap());

        let next = installed.0.join("next.ttf");
        std::fs::write(&next, [0; 16]).unwrap();
        std::fs::rename(next, installed.file()).unwrap();
        assert_eq!(draw(&stack, "AV"), draw(&expected, "AV"));

        std::fs::remove_file(installed.file()).unwrap();
        assert_eq!(draw(&stack, "日W"), draw(&expected, "日W"));
    }
}

#[cfg(test)]
mod tests {
    use ab_glyph::{Font as _, FontRef};

    use super::FontDiscovery;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_system_fallback_contains_japanese_glyphs() {
        let mut discovery = FontDiscovery::new();
        let font = discovery
            .font_for_char('日')
            .expect("macOS should expose a Japanese system fallback font");
        let font = FontRef::try_from_slice_and_index(font.data.as_ref(), font.index)
            .expect("the discovered system font should be valid");
        assert_ne!(font.glyph_id('日').0, 0);
    }
}
