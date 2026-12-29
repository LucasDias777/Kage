//! O pedido que o subaplicativo manda por `WM_COPYDATA`: que barra e como pintar. Este arquivo é lido
//! pelos dois lados, a peça e o `kage-taskbar`.

use windows_core::{GUID, HSTRING};

/// Muda junto com o formato do pedido.
pub const VERSION: usize = 0x4B41_4702;

/// Janela que recebe os pedidos. Leva a versão do Kage no nome: depois de uma atualização, a peça antiga
/// continua no Explorer até ele fechar, e não pode ser tomada pela nova.
pub fn window_class() -> HSTRING {
    HSTRING::from(concat!("KageTaskbarXaml-", env!("CARGO_PKG_VERSION")))
}

/// O nome da peça para o Windows.
pub const CLSID: GUID = GUID::from_u128(0x6b1f0c52_8e0d_4c3f_9a54_3d0f6f3f7a11);

pub const NORMAL: u32 = 0;
pub const OPAQUE: u32 = 1;
pub const BLUR: u32 = 3;
pub const ACRYLIC: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    /// Janela de quem pede. Quando ela some, tudo volta ao normal.
    pub owner: isize,
    pub bar: isize,
    pub style: u32,
    /// `0xRRGGBBAA`.
    pub color: u32,
    /// A linha de cima da barra: 1 à vista, 0 escondida.
    pub line: u32,
    /// Raio do desfoque, em pontos.
    pub blur: u32,
}

impl Order {
    /// A barra como o Windows desenha.
    pub fn is_plain(&self) -> bool {
        self.style == NORMAL && self.line != 0
    }

    /// O pedido dentro da mensagem, se for deste formato.
    pub fn read(version: usize, bytes: &[u8]) -> Option<Self> {
        if version != VERSION || bytes.len() != size_of::<Self>() {
            return None;
        }
        Some(unsafe { bytes.as_ptr().cast::<Self>().read_unaligned() })
    }
}
