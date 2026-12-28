//! As skins instaladas, como a aba Skins mostra: nome no idioma escolhido, assuntos das skins do Kage
//! e pacotes de terceiros.

use std::path::PathBuf;

use kage_core::{Config, language, skin_key, t};
use kage_skins::bundled::{self, Group};

/// Uma skin instalada. Pacotes copiados para outra tela (`Mond2`) entram como a mesma skin.
#[derive(Clone)]
pub struct SkinGroup {
    pub key: String,
    /// Nome da pasta; na tela aparece o de [`SkinGroup::name`].
    folder: String,
    pub suite: String,
    pub config: String,
    pub ini: PathBuf,
}

impl SkinGroup {
    /// As do Kage têm nome em cada idioma; as outras, o da pasta.
    pub fn name(&self) -> String {
        match bundled::find(&self.config) {
            Some(skin) => skin.names[language().index()].to_string(),
            None => self.folder.clone(),
        }
    }

    /// Para a busca: o nome no idioma da tela, o da pasta e o pacote.
    pub fn searchable(&self) -> String {
        format!("{} {} {}", self.name(), self.folder, self.suite)
    }

    pub fn is_bundled(&self) -> bool {
        bundled::find(&self.config).is_some()
    }

    fn order(&self) -> (bool, String, usize, String) {
        let place = bundled::find(&self.config).and_then(|s| bundled::SKINS.iter().position(|o| std::ptr::eq(o, s)));
        // As do Kage primeiro, por assunto; depois os pacotes, em ordem alfabética.
        (place.is_none(), self.suite.to_lowercase(), place.unwrap_or(0), self.folder.to_lowercase())
    }
}

/// Agrupa as skins instaladas pela chave: `Mond\Clock` e `Mond2\Clock` viram "Clock" do pacote "Mond".
pub fn groups(installed: Vec<(String, PathBuf)>) -> Vec<SkinGroup> {
    let mut groups: Vec<SkinGroup> = Vec::new();
    for (config, ini) in installed {
        let key = skin_key(&config);
        let original_suite = config.split('\\').next().unwrap_or(&config).to_string();
        let copy = original_suite.ends_with(|c: char| c.is_ascii_digit());
        match groups.iter_mut().find(|g| g.key == key) {
            // Fica com o pacote original (sem número no fim) quando ele existe.
            Some(group) if !copy => {
                group.config = config.clone();
                group.ini = ini;
                group.suite = original_suite;
            }
            Some(_) => {}
            None => groups.push(SkinGroup {
                folder: config.rsplit('\\').next().unwrap_or(&config).to_string(),
                suite: original_suite.trim_end_matches(|c: char| c.is_ascii_digit()).trim().to_string(),
                key,
                config,
                ini,
            }),
        }
    }
    groups.sort_by_key(SkinGroup::order);
    groups
}

/// Uma linha do menu à esquerda da aba Skins.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    All,
    Active,
    Favorites,
    /// Um assunto das skins do Kage.
    Topic(Group),
    /// Um pacote de terceiros.
    Suite(String),
}

impl Filter {
    pub fn label(&self) -> String {
        match self {
            Self::All => t("Todas as skins").into(),
            Self::Active => t("Ligadas").into(),
            Self::Favorites => t("Favoritas").into(),
            Self::Topic(Group::Time) => t("Hora e data").into(),
            Self::Topic(Group::Computer) => t("Computador").into(),
            Self::Topic(Group::Sound) => t("Música e som").into(),
            Self::Topic(Group::Daily) => t("Dia a dia").into(),
            Self::Suite(name) => name.clone(),
        }
    }

    /// Posição do ícone na lista da tela (`NavItem` da aba Skins).
    pub fn icon(&self) -> i32 {
        match self {
            Self::All => 0,
            Self::Active => 1,
            Self::Favorites => 2,
            Self::Topic(Group::Time) => 3,
            Self::Topic(Group::Computer) => 4,
            Self::Topic(Group::Sound) => 5,
            Self::Topic(Group::Daily) => 6,
            Self::Suite(_) => 7,
        }
    }

    pub fn matches(&self, group: &SkinGroup, config: &Config) -> bool {
        match self {
            Self::All => true,
            Self::Active => config.skins.items.iter().any(|e| e.active && skin_key(&e.config) == group.key),
            Self::Favorites => config.is_favorite(&group.key),
            Self::Topic(topic) => bundled::find(&group.config).is_some_and(|s| s.group == *topic),
            Self::Suite(suite) => !group.is_bundled() && *suite == group.suite,
        }
    }
}

/// As linhas do menu: só os assuntos e pacotes que têm skin à vista.
pub fn filters(groups: &[SkinGroup], config: &Config) -> Vec<Filter> {
    let shown: Vec<&SkinGroup> = groups.iter().filter(|g| !config.is_hidden(&g.key)).collect();
    let mut list = vec![Filter::All, Filter::Active, Filter::Favorites];
    list.extend(Group::ALL.map(Filter::Topic).into_iter().filter(|f| shown.iter().any(|g| f.matches(g, config))));
    for group in shown.iter().filter(|g| !g.is_bundled()) {
        let filter = Filter::Suite(group.suite.clone());
        if !list.contains(&filter) {
            list.push(filter);
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(names: &[&str]) -> Vec<SkinGroup> {
        groups(names.iter().map(|n| (n.to_string(), PathBuf::from(format!("{n}.ini")))).collect())
    }

    #[test]
    fn kage_skins_come_first_by_topic_and_packages_after() {
        let groups = installed(&["Mond2\\Clock", "Mond\\Clock", "Abc\\Disk", "Kage\\Lixeira", "Kage\\Fusos", "Kage\\Relógio"]);
        let names: Vec<(String, &str)> = groups.iter().map(|g| (g.name(), g.suite.as_str())).collect();
        let wanted = [("Relógio", "Kage"), ("Fusos", "Kage"), ("Lixeira", "Kage"), ("Disk", "Abc"), ("Clock", "Mond")];
        assert_eq!(names, wanted.map(|(n, s)| (n.to_string(), s)));
        assert_eq!(groups[4].ini, PathBuf::from("Mond\\Clock.ini"), "a cópia da outra tela é a mesma skin");
    }

    #[test]
    fn menu_only_has_what_there_is_to_see() {
        let groups = installed(&["Kage\\Fusos", "Kage\\Lixeira", "Abc\\Disk"]);
        let mut config = Config::default();
        let of = |c: &Config| filters(&groups, c)[3..].to_vec();
        assert_eq!(of(&config), [Filter::Topic(Group::Time), Filter::Topic(Group::Computer), Filter::Suite("Abc".into())]);
        config.set_hidden("abc\\disk", true);
        config.set_hidden("kage\\fusos", true);
        assert_eq!(of(&config), [Filter::Topic(Group::Computer)]);
    }
}
