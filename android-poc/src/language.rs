//! Share desktop translations with mobile, falling back to English per message.
use fluent_templates::fluent_bundle::{FluentArgs, FluentBundle, FluentResource};

static FILES: &[(&str, &[&str])] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));
const ENGLISH: &str = "en-US";

pub fn choices() -> impl Iterator<Item = (&'static str, &'static str)> {
    FILES.iter().map(|(locale, files)| {
        let name = files.iter().flat_map(|source| source.lines()).find_map(|line| line.strip_prefix("language-name = ")).unwrap_or(locale);
        (*locale, name)
    })
}

fn choose(preference: Option<&str>, system: &str) -> &'static str {
    if let Some((id, _)) = FILES.iter().find(|(id, _)| Some(*id) == preference) { return id; }
    for tag in system.split(',') {
        let tag = tag.trim().replace('_', "-");
        if let Some((id, _)) = FILES.iter().find(|(id, _)| id.eq_ignore_ascii_case(&tag)) { return id; }
        let base = tag.split('-').next().unwrap_or_default();
        if let Some((id, _)) = FILES.iter().find(|(id, _)| id.split('-').next().is_some_and(|s| s.eq_ignore_ascii_case(base))) { return id; }
    }
    ENGLISH
}

pub struct Messages {
    bundle: FluentBundle<FluentResource>,
    pub catalog: &'static str,
}

impl Messages {
    pub fn load(preference: Option<&str>, platform: &crate::Platform) -> Self {
        let system = platform("languages", "", "").ok().flatten().unwrap_or_default();
        let locale = choose(preference, &system);
        let mut bundle = FluentBundle::new(vec![locale.parse().expect("language tag")]);
        // The only interpolated values are counts in left-to-right labels.
        // Avoid emitting direction markers as missing glyphs in the UI font.
        bundle.set_use_isolating(false);
        // Keep only the selected language and English in memory after a switch.
        for lang in std::iter::once(ENGLISH).chain((locale != ENGLISH).then_some(locale)) {
            for source in FILES.iter().find(|(id, _)| *id == lang).unwrap().1 {
                let resource = FluentResource::try_new((*source).to_owned()).unwrap_or_else(|(partial, _)| partial);
                bundle.add_resource_overriding(resource);
            }
        }
        Self { bundle, catalog: locale.split('-').next().unwrap() }
    }

    pub fn text(&self, id: &str) -> String { self.format(id, None) }

    pub fn format(&self, id: &str, args: Option<&FluentArgs<'_>>) -> String {
        let pattern = self.bundle.get_message(id).and_then(|message| message.value()).expect("translation exists");
        self.bundle.format_pattern(pattern, args, &mut Vec::new()).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_overrides_device_languages_and_unknown_locales_fall_back() {
        assert_eq!(choose(None, "fr-CA,pt_BR,en"), "pt-BR");
        assert_eq!(choose(None, "es-MX,pt-BR"), "es-ES");
        assert_eq!(choose(Some("en-US"), "pt-BR"), "en-US");
        assert_eq!(choose(Some("unavailable"), "pt"), "pt-BR");
        assert_eq!(choose(None, "unknown"), ENGLISH);
        let portuguese = Messages::load(None, &|_, _, _| Ok(Some("pt-BR".into())));
        assert_eq!(portuguese.text("mobile-pair-pc"), "Parear este PC");
        assert_eq!(portuguese.text("nav-library"), "Biblioteca");
        assert_eq!(portuguese.catalog, "pt");
        assert_eq!(portuguese.text("ui-play-all"), "Reproduzir tudo");
        for (n, label) in [(1, "1 faixa"), (14, "14 faixas")] {
            let mut args = FluentArgs::new();
            args.set("count", n);
            let text = portuguese.format("status-songs", Some(&args));
            assert_eq!(text, label);
        }
        let mut args = FluentArgs::new();
        args.set("found", 2);
        args.set("total", 14);
        assert_eq!(portuguese.format("ui-find-count", Some(&args)), "2 de 14");
    }

    #[test]
    fn shared_mobile_catalogs_are_complete() {
        let english = include_str!("../../locales/en-US/android-poc.ftl");
        for (locale, name) in choices() {
            let messages = Messages::load(Some(locale), &|_, _, _| Err(()));
            assert_eq!(name, messages.text("language-name"));
            let sources = FILES.iter().find(|(id, _)| *id == locale).unwrap().1;
            let defined: std::collections::HashSet<_> = sources.iter().flat_map(|source| source.lines())
                .filter_map(|line| line.split_once(" = ").map(|(id, _)| id)).collect();
            let mobile = english.lines().filter_map(|line| line.split_once(" = ").map(|(id, _)| id));
            let shared = [include_str!("lib.rs"), include_str!("ui.rs")].into_iter()
                .flat_map(|source| source.split("tr!(\"").skip(1)).filter_map(|s| s.split_once('"').map(|(id, _)| id));
            for id in mobile.chain(shared) {
                assert!(defined.contains(id), "{locale}: {id}");
                if !matches!(id, "status-songs" | "ui-find-count") { assert!(!messages.text(id).is_empty()); }
            }
        }
    }
}
