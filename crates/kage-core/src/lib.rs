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

pub use config::*;
pub use kage_text::{Language, has_translation, language, set_language, t, tf};
pub use monitor_id::*;

use std::path::PathBuf;

/// Classe da janela invisível do motor, que recebe os avisos da janela do Kage.
pub const ENGINE_WINDOW_CLASS: &str = "KageSystemEvents";
/// WM_APP + 16: recarregar a configuração.
pub const MSG_RELOAD: u32 = 0x8000 + 16;
/// WM_APP + 17: encerrar o motor.
pub const MSG_QUIT: u32 = 0x8000 + 17;

/// Propriedade (SetPropW) que marca a janela do Kage, para o motor e uma segunda cópia a acharem.
pub const UI_WINDOW_PROP: &str = "KageJanela";
/// Mensagem registrada (RegisterWindowMessageW) que pede à janela aberta para mostrar uma tela.
pub const UI_COMMAND_MESSAGE: &str = "KageJanelaComando";

/// Telas que a bandeja (ou uma segunda abertura) pede à janela. Na linha de comando:
/// `kage.exe --abrir atualizacoes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiCommand {
    Show = 0,
    Updates = 1,
    Customize = 2,
    News = 3,
    /// O motor achou versão nova com a janela aberta: ela avisa num cartão, sem abrir diálogo.
    NewVersion = 4,
    /// "Instalar agora" na notificação do Windows: baixa e instala mostrando o andamento.
    Install = 5,
}

/// Endereços que os botões da notificação do Windows abrem (`kage:atualizar`). O Windows chama o
/// `kage.exe` com eles.
pub const URL_SCHEME: &str = "kage";
/// O pedido do botão "Depois" (`kage:depois/0.2.0`), que não abre a janela.
pub const URL_LATER: &str = "depois";

impl UiCommand {
    pub fn arg(self) -> &'static str {
        match self {
            Self::Show => "inicio",
            Self::Updates => "atualizacoes",
            Self::Customize => "customizar",
            Self::News => "novidades",
            Self::NewVersion => "versao-nova",
            Self::Install => "atualizar",
        }
    }

    const ALL: [Self; 6] = [Self::Show, Self::Updates, Self::Customize, Self::News, Self::NewVersion, Self::Install];

    pub fn from_arg(arg: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.arg() == arg)
    }

    pub fn from_code(code: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|c| *c as usize == code)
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

pub fn engine_log_path() -> PathBuf {
    data_dir().join("engine.log")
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
        for command in UiCommand::ALL {
            assert_eq!(UiCommand::from_code(command as usize), Some(command));
            assert_eq!(UiCommand::from_arg(command.arg()), Some(command));
        }
    }
}
