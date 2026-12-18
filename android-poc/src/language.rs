//! Share desktop translations with mobile, falling back to English per message.
use fluent_templates::fluent_bundle::{FluentBundle, FluentResource};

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
        // The mobile interface uses plain labels without arguments. Keep only
        // the selected language and English in memory, even after a switch.
        for lang in std::iter::once(ENGLISH).chain((locale != ENGLISH).then_some(locale)) {
            for source in FILES.iter().find(|(id, _)| *id == lang).unwrap().1 {
                let resource = FluentResource::try_new((*source).to_owned()).unwrap_or_else(|(partial, _)| partial);
                bundle.add_resource_overriding(resource);
            }
        }
        Self { bundle, catalog: locale.split('-').next().unwrap() }
    }

    pub fn text(&self, id: &str) -> String {
        let pattern = self.bundle.get_message(id).and_then(|message| message.value()).expect("translation exists");
        self.bundle.format_pattern(pattern, None, &mut Vec::new()).into_owned()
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
    }

    #[test]
    fn shared_mobile_catalogs_are_complete_and_can_render_without_arguments() {
        let english = include_str!("../../locales/en-US/android-poc.ftl");
        for (locale, name) in choices() {
            let messages = Messages::load(Some(locale), &|_, _, _| Err(()));
            assert_eq!(name, messages.text("language-name"));
            let sources = FILES.iter().find(|(id, _)| *id == locale).unwrap().1;
            for line in english.lines().filter(|line| line.starts_with("phone-") || line.starts_with("mobile-")) {
                let (id, _) = line.split_once(" = ").unwrap();
                assert!(sources.iter().any(|source| source.contains(&format!("{id} = "))), "{locale}: {id}");
                assert!(!messages.text(id).is_empty());
            }
        }
    }
}
