//! Configuração e biblioteca do Kage, compartilhadas pela janela (`kage`) e pelo motor
//! (`kage-engine`).
//!
//! A janela edita e salva o `config.json`; o motor lê. Depois de salvar, a janela manda a
//! mensagem [`MSG_RELOAD`] para a janela invisível do motor ([`ENGINE_WINDOW_CLASS`]), e o motor
//! recarrega na hora, sem ficar conferindo o arquivo.

mod config;
pub mod library;
mod monitor_id;
pub mod release;
mod taskbar;
pub mod web;
pub mod window;

pub use config::*;
pub use kage_text::{Language, has_translation, language, set_language, t, tf};
pub use monitor_id::*;
pub use taskbar::*;

use std::path::PathBuf;

/// Classe da janela invisível do motor, que recebe os avisos da janela do Kage.
pub const ENGINE_WINDOW_CLASS: &str = "KageSystemEvents";
/// Classe da janela invisível do subaplicativo da barra de tarefas (`kage-engine.exe --taskbar`). Ele
/// atende às mesmas [`MSG_RELOAD`] e [`MSG_QUIT`] do motor.
pub const TASKBAR_WINDOW_CLASS: &str = "KageTaskbarEvents";
/// Propriedade que marca a janela do subaplicativo quando ele parou de mexer na barra, porque o Explorer
/// caiu duas vezes seguidas. Um [`MSG_RELOAD`] tenta de novo.
pub const TASKBAR_RESTING_PROP: &str = "KageBarraEmPausa";
/// A mesma coisa, quando a barra do Windows 11 não deixou o Kage entrar.
pub const TASKBAR_STUCK_PROP: &str = "KageBarraSemPeca";
/// WM_APP + 18: mostrar na barra uma aparência que ainda está sendo escolhida, sem gravar.
/// `wparam` = estilo ([`BarStyle::index`]) mais 256 com o botão da área de trabalho; `lparam` = cor
/// ([`BarColor::to_bits`]). Um [`MSG_RELOAD`] volta ao que está gravado.
pub const MSG_TRY_LOOK: u32 = 0x8000 + 18;
/// WM_APP + 20: refazer a barra do zero.
pub const MSG_START_OVER: u32 = 0x8000 + 20;
/// WM_APP + 19: anotar no registro o que a barra está vendo.
pub const MSG_REPORT: u32 = 0x8000 + 19;
/// WM_APP + 16: recarregar a configuração.
pub const MSG_RELOAD: u32 = 0x8000 + 16;
/// WM_APP + 17: encerrar o motor.
pub const MSG_QUIT: u32 = 0x8000 + 17;

/// Propriedade (SetPropW) que marca a janela do Kage, para o motor e uma segunda cópia a acharem.
pub const UI_WINDOW_PROP: &str = "KageJanela";
/// Mensagem registrada (RegisterWindowMessageW) que pede à janela aberta para mostrar uma tela.
pub const UI_COMMAND_MESSAGE: &str = "KageJanelaComando";

/// Quantos monitores a bandeja e os pedidos à janela sabem contar.
pub const MAX_MONITORS: usize = 16;

/// Telas que a bandeja (ou uma segunda abertura) pede à janela. Na linha de comando:
/// `kage.exe --abrir atualizacoes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiCommand {
    Show,
    Updates,
    Customize,
    News,
    /// O motor achou versão nova com a janela aberta: ela avisa num cartão, sem abrir diálogo.
    NewVersion,
    /// "Instalar agora" na notificação do Windows: baixa e instala mostrando o andamento.
    Install,
    /// A aba Barra de tarefas.
    Taskbar,
    /// A aba, já com o seletor de cor de uma situação, no monitor deste número. Zero: em todos.
    BarColor(BarScene, usize),
}

/// Endereços que os botões da notificação do Windows abrem (`kage:atualizar`). O Windows chama o
/// `kage.exe` com eles.
pub const URL_SCHEME: &str = "kage";
/// O pedido do botão "Depois" (`kage:depois/0.2.0`), que não abre a janela.
pub const URL_LATER: &str = "depois";

impl UiCommand {
    pub fn arg(self) -> String {
        let name = match self {
            Self::Show => "inicio",
            Self::Updates => "atualizacoes",
            Self::Customize => "customizar",
            Self::News => "novidades",
            Self::NewVersion => "versao-nova",
            Self::Install => "atualizar",
            Self::Taskbar => "barra",
            Self::BarColor(scene, _) => [
                "cor-area-de-trabalho",
                "cor-janela-aberta",
                "cor-janela-maximizada",
                "cor-iniciar",
                "cor-pesquisa",
                "cor-visao-de-tarefas",
                "cor-economia-de-bateria",
            ][scene.index()],
        };
        match self {
            Self::BarColor(_, monitor) if monitor > 0 => format!("{name}-{monitor}"),
            _ => name.to_string(),
        }
    }

    fn all() -> impl Iterator<Item = Self> {
        let plain = [Self::Show, Self::Updates, Self::Customize, Self::News, Self::NewVersion, Self::Install, Self::Taskbar];
        let colors = (0..=MAX_MONITORS).flat_map(|n| BarScene::ALL.map(|scene| Self::BarColor(scene, n)));
        plain.into_iter().chain(colors)
    }

    /// O número que vai na mensagem para a janela aberta.
    pub fn code(self) -> usize {
        match self {
            Self::Show => 0,
            Self::Updates => 1,
            Self::Customize => 2,
            Self::News => 3,
            Self::NewVersion => 4,
            Self::Install => 5,
            Self::Taskbar => 6,
            Self::BarColor(scene, monitor) => 100 + monitor * 10 + scene.index(),
        }
    }

    pub fn from_arg(arg: &str) -> Option<Self> {
        Self::all().find(|c| c.arg() == arg)
    }

    pub fn from_code(code: usize) -> Option<Self> {
        Self::all().find(|c| c.code() == code)
    }
}

/// O pedido dentro de um endereço `kage:atualizar`. O Windows pode pôr uma barra no fim.
pub fn url_request(arg: &str) -> Option<&str> {
    let (scheme, request) = arg.split_once(':')?;
    scheme.eq_ignore_ascii_case(URL_SCHEME).then(|| request.trim_matches('/'))
}

/// `%APPDATA%\Kage`.
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Kage")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn thumbnails_dir() -> PathBuf {
    data_dir().join("thumbnails")
}

/// As skins do Kage e os pacotes postos por ele: `%APPDATA%\Kage\Skins`.
pub fn skins_dir() -> PathBuf {
    data_dir().join("Skins")
}

/// Arquivos de passagem (a capa da música, um pacote de skins aberto): `%APPDATA%\Kage\temporarios`.
pub fn work_dir() -> PathBuf {
    data_dir().join("temporarios")
}

pub fn engine_log_path() -> PathBuf {
    data_dir().join("engine.log")
}

pub fn taskbar_log_path() -> PathBuf {
    data_dir().join("taskbar.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_addresses_become_requests() {
        assert_eq!(url_request("kage:atualizar").and_then(UiCommand::from_arg), Some(UiCommand::Install));
        assert_eq!(url_request("KAGE:atualizacoes/").and_then(UiCommand::from_arg), Some(UiCommand::Updates));
        assert_eq!(url_request("kage://atualizar/"), Some("atualizar"));
        assert_eq!(url_request("kage:depois/0.2.0").and_then(|r| r.split_once('/')), Some((URL_LATER, "0.2.0")));
        assert_eq!(url_request("http://exemplo"), None);
        assert_eq!(url_request("--abrir"), None);
        assert_eq!(url_request("kage:formatar").and_then(UiCommand::from_arg), None);
    }

    #[test]
    fn every_command_survives_the_message_and_the_command_line() {
        for command in UiCommand::all() {
            assert_eq!(UiCommand::from_code(command.code()), Some(command));
            assert_eq!(UiCommand::from_arg(&command.arg()), Some(command));
        }
    }
}
