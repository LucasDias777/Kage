//! Placa de vídeo: uso e memória pelos contadores do Windows (os do Gerenciador de Tarefas) e
//! temperatura pelo driver. Com mais de uma placa, vale a que tem mais memória própria.

use std::collections::HashMap;

use kage_skins::Gpu;
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter,
    D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERPERFDATA,
};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW,
    PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows_core::{PCWSTR, w};

pub struct Reader {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    luid: LUID,
    /// `luid_0x00000000_0x0000C2B4`, como os contadores escrevem.
    tag: String,
    name: String,
    total: f64,
}

impl Reader {
    pub fn open() -> Option<Self> {
        let (luid, name, total) = main_adapter()?;
        let mut reader = Self {
            query: PDH_HQUERY::default(),
            engines: PDH_HCOUNTER::default(),
            memory: PDH_HCOUNTER::default(),
            luid,
            tag: format!("luid_0x{:08x}_0x{:08x}", luid.HighPart, luid.LowPart),
            name,
            total,
        };
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut reader.query) != 0 {
                return None;
            }
            PdhAddEnglishCounterW(reader.query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut reader.engines);
            PdhAddEnglishCounterW(reader.query, w!("\\GPU Adapter Memory(*)\\Dedicated Usage"), 0, &mut reader.memory);
            // O uso é a diferença entre duas coletas.
            PdhCollectQueryData(reader.query);
        }
        Some(reader)
    }

    pub fn read(&mut self) -> Gpu {
        unsafe { PdhCollectQueryData(self.query) };
        let of_this = |list: Vec<(String, f64)>| list.into_iter().filter(|(name, _)| name.contains(&self.tag)).collect::<Vec<_>>();
        Gpu {
            name: self.name.clone(),
            usage: busiest_engine(&of_this(values(self.engines))),
            memory_used: of_this(values(self.memory)).iter().map(|(_, v)| v).sum(),
            memory_total: self.total,
            temperature: temperature(self.luid),
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// Placa com mais memória própria: LUID, nome curto e memória em bytes.
fn main_adapter() -> Option<(LUID, String, f64)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut best: Option<(LUID, String, f64)> = None;
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let Ok(desc) = adapter.GetDesc1() else { continue };
            let memory = desc.DedicatedVideoMemory as f64;
            if best.as_ref().is_none_or(|(_, _, m)| memory > *m) {
                let end = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
                best = Some((desc.AdapterLuid, short_name(&String::from_utf16_lossy(&desc.Description[..end])), memory));
            }
        }
        best
    }
}

/// "NVIDIA GeForce RTX 4070 SUPER" vira "GeForce RTX 4070 SUPER".
fn short_name(name: &str) -> String {
    let name = name.replace("(R)", "").replace("(TM)", "");
    let name = name.trim();
    ["NVIDIA ", "AMD ", "Intel "].iter().find_map(|maker| name.strip_prefix(maker)).unwrap_or(name).trim().to_string()
}

/// Sem limitar a 100: o uso de cada programa numa placa de vários núcleos soma mais que isso (pdh.h).
const PDH_FMT_NOCAP100: PDH_FMT = PDH_FMT(0x8000);

fn values(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    let format = PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100.0);
    unsafe {
        let (mut size, mut count) = (0u32, 0u32);
        if PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None) != PDH_MORE_DATA {
            return Vec::new();
        }
        // Os nomes vêm no fim da mesma memória, por isso o tamanho é em bytes; u64 dá o alinhamento.
        let mut buffer = vec![0u64; size as usize / 8 + 1];
        let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, Some(items)) != 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(items, count as usize)
            .iter()
            .filter(|item| item.FmtValue.CStatus <= 1)
            .map(|item| (item.szName.to_string().unwrap_or_default().to_ascii_lowercase(), item.FmtValue.Anonymous.doubleValue))
            .collect()
    }
}

/// Como o Gerenciador de Tarefas: soma os programas em cada parte da placa (3D, vídeo, cópia...) e
/// mostra a parte mais ocupada.
fn busiest_engine(list: &[(String, f64)]) -> f64 {
    let mut engines: HashMap<&str, f64> = HashMap::new();
    for (name, value) in list {
        *engines.entry(name.split_once("_luid").map_or(name.as_str(), |(_, engine)| engine)).or_default() += value;
    }
    engines.into_values().fold(0.0, f64::max).clamp(0.0, 100.0)
}

/// Graus Celsius, quando o driver conta (WDDM 2.4 em diante).
fn temperature(luid: LUID) -> Option<f64> {
    unsafe {
        let mut open = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: luid, hAdapter: 0 };
        D3DKMTOpenAdapterFromLuid(&mut open).ok().ok()?;
        let mut data = D3DKMT_ADAPTER_PERFDATA::default();
        let mut info = D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: (&mut data as *mut D3DKMT_ADAPTER_PERFDATA).cast(),
            PrivateDriverDataSize: size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
        };
        let asked = D3DKMTQueryAdapterInfo(&mut info).ok();
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: open.hAdapter });
        asked.ok()?;
        // Décimos de grau; 0 é placa que não conta.
        (data.Temperature > 0).then(|| f64::from(data.Temperature) / 10.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_is_the_busiest_engine_not_the_sum() {
        let list = [
            ("pid_10_luid_0x0_0x1_phys_0_eng_0_engtype_3d", 30.0),
            ("pid_22_luid_0x0_0x1_phys_0_eng_0_engtype_3d", 12.0),
            ("pid_22_luid_0x0_0x1_phys_0_eng_5_engtype_videodecode", 20.0),
        ]
        .map(|(n, v)| (n.to_string(), v));
        assert_eq!(busiest_engine(&list), 42.0);
        assert_eq!(busiest_engine(&[]), 0.0);
        assert_eq!(short_name("NVIDIA GeForce RTX 4070 SUPER"), "GeForce RTX 4070 SUPER");
        assert_eq!(short_name("Intel(R) UHD Graphics 630"), "UHD Graphics 630");
    }

    /// Lê a placa de verdade e mostra; não falha em máquina sem placa.
    #[test]
    #[ignore = "conferência: mostra o que a placa deste computador responde"]
    fn show_this_computer() {
        let Some(mut reader) = Reader::open() else { return };
        std::thread::sleep(std::time::Duration::from_secs(1));
        let started = std::time::Instant::now();
        let gpu = reader.read();
        println!("{gpu:?} em {:?}", started.elapsed());
    }
}
