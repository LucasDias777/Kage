//! As skins que vêm com o Kage, no pacote `Kage`: todas desenhadas para ele, com a fonte própria Kage
//! Display.
//!
//! Os arquivos vão dentro do executável, porque a atualização pelo app troca só os `.exe`. A janela
//! chama [`install`] ao abrir. Fontes, ícones e textos são regravados quando mudam. O `.ini` de cada
//! skin e o estilo comum são do usuário: só são trocados por uma versão nova enquanto ninguém mexeu
//! neles, e a skin que ele apagou não volta. Quem lembra disso é a lista [`LEDGER`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Pacote das skins do Kage, dentro da pasta de skins.
pub const SUITE: &str = "Kage";
/// Configuração do Relógio, como aparece no `config.json`.
pub const CLOCK_CONFIG: &str = "Kage\\Relógio";

/// De que assunto é a skin, para o menu da janela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Time,
    Computer,
    Sound,
    Daily,
}

impl Group {
    pub const ALL: [Self; 4] = [Self::Time, Self::Computer, Self::Sound, Self::Daily];
}

/// Uma skin do Kage.
pub struct Bundled {
    /// Nome em português, em inglês e em espanhol. O primeiro é também o da pasta e o do arquivo.
    pub names: [&'static str; 3],
    pub group: Group,
    ini: &'static str,
}

macro_rules! skin {
    ($name:literal, $file:literal, $group:ident, $en:literal, $es:literal) => {
        Bundled {
            names: [$name, $en, $es],
            group: Group::$group,
            ini: include_str!(concat!("../../../assets/skins/Kage/skins/", $file, ".ini")),
        }
    };
}

pub static SKINS: [Bundled; 30] = [
    skin!("Relógio", "Relogio", Time, "Clock", "Reloj"),
    skin!("Relógio de Ponteiros", "Ponteiros", Time, "Analog Clock", "Reloj de Agujas"),
    skin!("Relógio Alto", "RelogioAlto", Time, "Tall Clock", "Reloj Alto"),
    skin!("Calendário", "Calendario", Time, "Calendar", "Calendario"),
    skin!("Fusos", "Fusos", Time, "World Clock", "Husos Horarios"),
    skin!("Contagem", "Contagem", Time, "Countdown", "Cuenta Atrás"),
    skin!("Cronômetro", "Cronometro", Time, "Stopwatch", "Cronómetro"),
    skin!("Foco", "Foco", Time, "Focus", "Enfoque"),
    skin!("Progresso", "Progresso", Time, "Progress", "Progreso"),
    skin!("Saudação", "Saudacao", Time, "Greeting", "Saludo"),
    skin!("Sistema", "Sistema", Computer, "System", "Sistema"),
    skin!("Processador", "Processador", Computer, "Processor", "Procesador"),
    skin!("Placa de Vídeo", "PlacaDeVideo", Computer, "Graphics Card", "Tarjeta Gráfica"),
    skin!("Memória", "Memoria", Computer, "Memory", "Memoria"),
    skin!("Programas", "Programas", Computer, "Programs", "Programas"),
    skin!("Discos", "Discos", Computer, "Disks", "Discos"),
    skin!("Rede", "Rede", Computer, "Network", "Red"),
    skin!("Latência", "Latencia", Computer, "Latency", "Latencia"),
    skin!("Bateria", "Bateria", Computer, "Battery", "Batería"),
    skin!("Lixeira", "Lixeira", Computer, "Recycle Bin", "Papelera"),
    skin!("Tocando Agora", "Tocando", Sound, "Now Playing", "Sonando Ahora"),
    skin!("Ondas", "Ondas", Sound, "Sound Waves", "Ondas"),
    skin!("Volume", "Volume", Sound, "Volume", "Volumen"),
    skin!("Clima", "Clima", Daily, "Weather", "Clima"),
    skin!("Lua", "Lua", Daily, "Moon", "Luna"),
    skin!("Notas", "Notas", Daily, "Notes", "Notas"),
    skin!("Tarefas", "Tarefas", Daily, "Tasks", "Tareas"),
    skin!("Atalhos", "Atalhos", Daily, "Shortcuts", "Accesos Directos"),
    skin!("Busca", "Busca", Daily, "Search", "Búsqueda"),
    skin!("Energia", "Energia", Daily, "Power", "Energía"),
];

/// Arquivos de `@Resources` que são só do Kage: voltam ao original se mudarem.
const RESOURCES: [(&str, &[u8]); 9] = [
    ("Fonts\\KageDisplay.otf", include_bytes!("../../../assets/skins/Kage/recursos/KageDisplay.otf")),
    ("Fonts\\Quicksand.otf", include_bytes!("../../../assets/skins/Kage/recursos/Quicksand.otf")),
    ("Fonts\\OFL-Quicksand.txt", include_bytes!("../../../assets/skins/Kage/recursos/OFL-Quicksand.txt")),
    ("Icones.inc", include_bytes!("../../../assets/skins/Kage/recursos/Icones.inc")),
    ("ISC-Lucide.txt", include_bytes!("../../../assets/skins/Kage/recursos/ISC-Lucide.txt")),
    ("Capa.png", include_bytes!("../../../assets/skins/Kage/recursos/Capa.png")),
    ("Idiomas\\pt.inc", include_bytes!("../../../assets/skins/Kage/recursos/Idiomas/pt.inc")),
    ("Idiomas\\en.inc", include_bytes!("../../../assets/skins/Kage/recursos/Idiomas/en.inc")),
    ("Idiomas\\es.inc", include_bytes!("../../../assets/skins/Kage/recursos/Idiomas/es.inc")),
];

/// O visual comum: o usuário pode mudar as cores de todas de uma vez.
const STYLES: [(&str, &str); 2] = [
    ("@Resources\\Estilo.inc", include_str!("../../../assets/skins/Kage/recursos/Estilo.inc")),
    ("@Resources\\Painel.inc", include_str!("../../../assets/skins/Kage/recursos/Painel.inc")),
];

/// O que o Kage gravou da última vez, um arquivo por linha: conta do conteúdo e caminho.
const LEDGER: &str = "@Resources\\Kage.lista";

/// A skin do Kage com esta configuração (`Kage\Fusos`).
pub fn find(config: &str) -> Option<&'static Bundled> {
    let (suite, name) = config.split_once('\\')?;
    if !suite.eq_ignore_ascii_case(SUITE) {
        return None;
    }
    let name = name.to_lowercase();
    SKINS.iter().find(|s| s.names[0].to_lowercase() == name)
}

/// Se a pasta é o pacote que o Kage instala, e não um de outra pessoa com o mesmo nome.
pub fn is_suite(folder: &Path) -> bool {
    folder.file_name().is_some_and(|n| n.eq_ignore_ascii_case(SUITE))
        && (folder.join(LEDGER).is_file() || folder.join("Relógio").join("Relógio.ini").is_file())
}

/// O `.ini` do Relógio dentro da pasta de skins.
pub fn clock_ini(skins_path: &Path) -> PathBuf {
    skins_path.join(CLOCK_CONFIG).join("Relógio.ini")
}

/// Põe as skins do Kage na pasta de skins, ou atualiza as que estão lá. `small_screen` vale para a
/// primeira instalação do Relógio: numa tela principal com menos de 1440 linhas ele começa na escala
/// 1,06 (a 1,30 do arquivo é a de uma tela de 2560x1440).
///
/// Um arquivo que não grava (fonte em uso, pasta sem permissão) não impede os outros; o erro do
/// primeiro volta para quem chamou, e a próxima abertura tenta de novo.
pub fn install(skins_path: &Path, small_screen: bool) -> Result<(), String> {
    let root = skins_path.join(SUITE);
    let mut first_error = None;
    let mut put = |path: &Path, bytes: &[u8]| match write(path, bytes) {
        Ok(()) => true,
        Err(e) => {
            first_error.get_or_insert_with(|| format!("{}: {e}", path.display()));
            false
        }
    };
    for (relative, bytes) in RESOURCES {
        let path = root.join("@Resources").join(relative);
        if !std::fs::read(&path).is_ok_and(|current| current == bytes) {
            put(&path, bytes);
        }
    }

    let before = read_ledger(&root);
    let mut ledger = before.clone();
    let skins = SKINS.iter().map(|skin| {
        let name = skin.names[0];
        let text = if skin.names[0] == "Relógio" { clock_text(small_screen, skin.ini) } else { skin.ini.to_string() };
        (format!("{name}\\{name}.ini"), text)
    });
    for (relative, text) in STYLES.iter().map(|(p, t)| (p.to_string(), t.to_string())).chain(skins) {
        let path = root.join(&relative);
        let fresh = hash(text.as_bytes());
        let replace = match (std::fs::read(&path), before.get(&relative)) {
            // Nunca esteve aqui: entra. Estava e sumiu: o usuário apagou, e fica apagada.
            (Err(_), known) => known.is_none(),
            // Como o Kage deixou: troca pela versão nova. Mexida por alguém: fica.
            (Ok(current), Some(known)) => hash(&current) == *known && fresh != *known,
            (Ok(_), None) => false,
        };
        if replace && put(&path, text.as_bytes()) {
            ledger.insert(relative, fresh);
        }
    }
    if ledger != before {
        let text: String = ledger.iter().map(|(path, hash)| format!("{hash:016x} {path}\n")).collect();
        put(&root.join(LEDGER), text.as_bytes());
    }
    first_error.map_or(Ok(()), Err)
}

fn read_ledger(root: &Path) -> BTreeMap<String, u64> {
    let text = std::fs::read_to_string(root.join(LEDGER)).unwrap_or_default();
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(hash, path)| Some((path.to_string(), u64::from_str_radix(hash, 16).ok()?)))
        .collect()
}

/// FNV-1a: sempre a mesma conta, em qualquer versão do Kage.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}

fn clock_text(small_screen: bool, ini: &str) -> String {
    if small_screen {
        ini.replace("\nEscala=1.30", "\nEscala=1.06").replace("\nEspacoDia=12.26", "\nEspacoDia=10")
    } else {
        ini.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DateTime, Demo, Item, NoSystem, OptionKind, Skin, TextMeasurer, TextStyle};
    use std::collections::BTreeMap;

    struct Measurer;

    impl TextMeasurer for Measurer {
        fn measure_text(&self, text: &str, style: &TextStyle) -> (f32, f32) {
            (text.chars().count() as f32 * style.size_px * 0.6, style.size_px * 1.25)
        }
        fn image_size(&self, _path: &Path) -> Option<(f32, f32)> {
            None
        }
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("kage-bundled-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn variable(ini: &Path, name: &str) -> String {
        let text = std::fs::read_to_string(ini).unwrap();
        let prefix = format!("{name}=");
        text.lines().find_map(|l| l.strip_prefix(&prefix)).unwrap().to_string()
    }

    #[test]
    fn installs_clock_and_fonts() {
        let root = temp_root("instala");
        install(&root, false).unwrap();
        let fonts = root.join("Kage").join("@Resources").join("Fonts");
        for name in ["KageDisplay.otf", "Quicksand.otf", "OFL-Quicksand.txt"] {
            assert!(fonts.join(name).is_file(), "{name}");
        }
        let ini = clock_ini(&root);
        assert_eq!(variable(&ini, "Escala"), "1.30");
        assert_eq!(variable(&ini, "EspacoDia"), "12.26");

        // O motor lê o Relógio: dia em Kage Display, data e horário em Quicksand, em português.
        let mut skin = Skin::load(&ini, &root).unwrap();
        assert_eq!(skin.config, CLOCK_CONFIG);
        assert!(skin.warnings.is_empty(), "{:?}", skin.warnings);
        let now = DateTime { year: 2026, month: 3, day: 3, weekday: 2, hour: 9, minute: 5, second: 0, day_of_year: 62 };
        let frame = skin.update(&now, &Measurer, &NoSystem);
        let texts: Vec<(&str, &str)> = frame
            .items
            .iter()
            .filter_map(|i| if let Item::Text(t) = i { Some((t.text.as_str(), t.style.face.as_str())) } else { None })
            .collect();
        assert_eq!(
            texts,
            vec![
                ("09:05", "Quicksand"),
                ("|", "Kage Display"),
                ("TERÇA", "Kage Display"),
                ("03  MARÇO,  2026.", "Quicksand")
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn small_screen_starts_smaller() {
        let root = temp_root("tela-menor");
        install(&root, true).unwrap();
        let ini = clock_ini(&root);
        assert_eq!(variable(&ini, "Escala"), "1.06");
        assert_eq!(variable(&ini, "EspacoDia"), "10");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_user_ini_and_restores_fonts() {
        let root = temp_root("mantem");
        install(&root, false).unwrap();
        let ini = clock_ini(&root);
        std::fs::write(&ini, "[Variables]\nEscala=2\n").unwrap();
        let font = root.join("Kage").join("@Resources").join("Fonts").join("KageDisplay.otf");
        std::fs::write(&font, b"velha").unwrap();

        install(&root, true).unwrap();
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), "[Variables]\nEscala=2\n", "o .ini do usuário fica");
        assert_eq!(std::fs::read(&font).unwrap(), RESOURCES[0].1, "a fonte volta à do Kage");
        let _ = std::fs::remove_dir_all(&root);
    }

    const NOW: DateTime = DateTime { year: 2026, month: 12, day: 27, weekday: 0, hour: 14, minute: 15, second: 9, day_of_year: 361 };

    #[test]
    fn untouched_files_follow_new_versions_and_deleted_skins_stay_deleted() {
        let root = temp_root("lista");
        install(&root, false).unwrap();
        let kage = root.join("Kage");
        let (moon, notes, style) = (kage.join("Lua\\Lua.ini"), kage.join("Notas\\Notas.ini"), kage.join(STYLES[0].0));
        // A versão "anterior" da Lua, como se o Kage a tivesse gravado; a cor, mexida pelo usuário.
        std::fs::write(&moon, "; versão velha").unwrap();
        let ledger = std::fs::read_to_string(kage.join(LEDGER)).unwrap();
        let old: String = ledger
            .lines()
            .map(|l| if l.ends_with("Lua.ini") { format!("{:016x} Lua\\Lua.ini\n", hash("; versão velha".as_bytes())) } else { format!("{l}\n") })
            .collect();
        std::fs::write(kage.join(LEDGER), old).unwrap();
        std::fs::write(&style, "[Variables]\nCor=1,2,3\n").unwrap();
        std::fs::remove_dir_all(notes.parent().unwrap()).unwrap();

        install(&root, false).unwrap();
        assert_eq!(std::fs::read_to_string(&moon).unwrap(), find("Kage\\Lua").unwrap().ini, "sem mexida, vem a nova");
        assert_eq!(std::fs::read_to_string(&style).unwrap(), "[Variables]\nCor=1,2,3\n", "a cor do usuário fica");
        assert!(!notes.exists(), "a que ele apagou não volta");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Cada skin, em cada idioma: carrega sem aviso, desenha, não deixa nome de variável nem de medida
    /// à vista e só usa na Kage Display letras que ela tem.
    #[test]
    fn system_title_opens_the_task_manager() {
        let root = temp_root("tarefas");
        install(&root, false).unwrap();
        let ini = root.join("Kage").join("Sistema").join("Sistema.ini");
        let mut skin = Skin::load_with(&ini, &root, "pt", &BTreeMap::new()).unwrap();
        skin.update(&NOW, &Measurer, &Demo::default());
        assert_eq!(skin.mouse_action(crate::MouseEvent::LeftUp, 30.0, 24.0).as_deref(), Some("[\"taskmgr.exe\"]"));
        assert_eq!(skin.mouse_action(crate::MouseEvent::LeftUp, 68.0, 108.0), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_skin_works_in_every_language() {
        let root = temp_root("todas");
        install(&root, false).unwrap();
        for skin in &SKINS {
            let ini = root.join("Kage").join(skin.names[0]).join(format!("{}.ini", skin.names[0]));
            for language in ["pt", "en", "es"] {
                let name = format!("{} em {language}", skin.names[0]);
                let mut s = Skin::load_with(&ini, &root, language, &BTreeMap::new()).unwrap();
                assert!(s.warnings.is_empty(), "{name}: {:?}", s.warnings);
                assert_eq!(find(&s.config).map(|b| b.names[0]), Some(skin.names[0]));
                for system in [&Demo::default() as &dyn crate::SystemProbe, &NoSystem] {
                    s.show_example();
                    let frame = s.update(&NOW, &Measurer, system);
                    assert!(!frame.items.is_empty() && frame.width > 20.0 && frame.height > 20.0, "{name} vazia");
                    for text in frame.items.iter().filter_map(|i| if let Item::Text(t) = i { Some(t) } else { None }) {
                        let gap = text.text.split('%').skip(1).any(|after| after.starts_with(|c: char| c.is_ascii_digit()));
                        assert!(!gap && !text.text.contains(['#', '[', ']', '"']), "{name}: {}", text.text);
                        assert!(text.style.face != "Kage Display" || text.text.to_uppercase().chars().all(|c| GLYPHS.contains(c)), "{name}: falta letra em {}", text.text);
                    }
                }
                for option in s.options() {
                    assert!(!option.label.is_empty() && !option.label.contains('#') && !option.help.contains('#'), "{name}: {option:?}");
                    if let OptionKind::Choice(choices) = &option.kind {
                        assert!(choices.iter().any(|(_, v)| *v == option.value), "{name}: {} não está entre as escolhas de {}", option.value, option.name);
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// As letras da Kage Display (tools/fonte/gerar_fonte.py).
    const GLYPHS: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZÁÂÃÇÉÊÍÓÔÕÚÑ0123456789.,:-/°%+|";
}
