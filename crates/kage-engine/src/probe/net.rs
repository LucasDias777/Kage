//! Rede para as skins: um texto da internet, o tempo de resposta de um endereço (ping) e o IP deste
//! computador.

use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};

use windows::Win32::NetworkManagement::IpHelper::{ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
    WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows_core::{HSTRING, PCWSTR, w};

/// Uma resposta maior que isto não é de nenhum serviço que o Kage usa.
const MAX_ANSWER: usize = 1024 * 1024;

struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn checked(raw: *mut core::ffi::c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// O texto de um endereço `https://`, com o certificado conferido pelo Windows. Só o nome do programa
/// vai junto. É pelo WinHTTP: o `HttpClient` do WinRT, que baixa as versões do GitHub, recusa o
/// certificado do Open-Meteo (0x80072F8F), que o resto do Windows aceita.
pub fn get_text(host: &str, path: &str) -> Option<String> {
    let agent = HSTRING::from(format!("Kage/{}", env!("CARGO_PKG_VERSION")));
    unsafe {
        let session = Handle::checked(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 5_000, 8_000, 8_000, 10_000);
        let server = Handle::checked(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::checked(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
        let wanted = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let slot = Some((&mut status as *mut u32).cast());
        WinHttpQueryHeaders(request.0, wanted, PCWSTR::null(), slot, &mut size, std::ptr::null_mut()).ok()?;
        if status != 200 {
            return None;
        }
        let (mut answer, mut piece) = (Vec::new(), [0u8; 8192]);
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, piece.as_mut_ptr().cast(), piece.len() as u32, &mut read).ok()?;
            if read == 0 {
                return String::from_utf8(answer).ok();
            }
            answer.extend_from_slice(&piece[..read as usize]);
            if answer.len() > MAX_ANSWER {
                return None;
            }
        }
    }
}

/// Milissegundos até o endereço, ou `None` se ele não respondeu em 1 segundo.
pub fn ping(address: &str) -> Option<f64> {
    let ip = resolve(address)?;
    unsafe {
        let handle = IcmpCreateFile().ok()?;
        let payload = *b"Kage";
        // Alinhado para a resposta, com folga para os dados e uma mensagem de erro.
        let mut reply = [0u64; 16];
        let count = IcmpSendEcho(
            handle,
            u32::from_ne_bytes(ip.octets()),
            payload.as_ptr().cast(),
            payload.len() as u16,
            None,
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            1000,
        );
        let _ = IcmpCloseHandle(handle);
        let first = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (count > 0 && first.Status == 0).then(|| f64::from(first.RoundTripTime).max(1.0))
    }
}

fn resolve(address: &str) -> Option<Ipv4Addr> {
    if let Ok(ip) = address.trim().parse() {
        return Some(ip);
    }
    (address.trim(), 0).to_socket_addrs().ok()?.find_map(|a| if let SocketAddr::V4(v4) = a { Some(*v4.ip()) } else { None })
}

/// IP deste computador na rede: o que o Windows usaria para sair para a internet. Nada é enviado;
/// ligar um soquete UDP só escolhe a placa.
pub fn local_ip() -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then(|| ip.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_answers() {
        assert_eq!(ping("127.0.0.1"), Some(1.0));
        assert_eq!(ping("não existe.invalid"), None);
    }
}
