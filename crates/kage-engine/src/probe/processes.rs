//! Programas que mais pesam, numa chamada só ao Windows. Os processos do mesmo programa somam (o
//! navegador abre dezenas), e a memória é a privada, a mesma coluna do Gerenciador de Tarefas.

use std::collections::HashMap;
use std::time::Instant;

use kage_skins::Process;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

/// Os maiores por processador e por memória.
#[derive(Clone, Debug, Default)]
pub struct Top {
    pub by_cpu: Vec<Process>,
    pub by_memory: Vec<Process>,
}

const KEEP: usize = 10;
/// Partes do próprio Windows que não são programas (a memória comprimida é a dos outros).
const WINDOWS_ITSELF: [&str; 4] = ["System", "Secure System", "Registry", "Memory Compression"];

#[derive(Default)]
pub struct Reader {
    /// Quando foi a última leitura e o tempo de processador de cada processo até ali.
    before: Option<(Instant, HashMap<usize, i64>)>,
    buffer: Vec<u64>,
}

impl Reader {
    pub fn read(&mut self) -> Top {
        let now = Instant::now();
        let cores = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
        let list = self.snapshot();
        let elapsed = self.before.as_ref().map(|(at, _)| now.duration_since(*at).as_secs_f64());
        let mut programs: HashMap<String, (f64, f64)> = HashMap::new();
        for p in &list {
            let spent = self.before.as_ref().and_then(|(_, t)| t.get(&p.id)).map_or(0, |old| (p.time - old).max(0));
            let cpu = elapsed.filter(|s| *s > 0.0).map_or(0.0, |s| spent as f64 / 1e7 / s / cores * 100.0);
            let entry = programs.entry(p.name.clone()).or_default();
            entry.0 += cpu;
            entry.1 += p.memory;
        }
        self.before = Some((now, list.into_iter().map(|p| (p.id, p.time)).collect()));
        let all: Vec<Process> = programs.into_iter().map(|(name, (cpu, memory))| Process { name, cpu, memory }).collect();
        let top = |key: fn(&Process) -> f64| {
            let mut sorted = all.clone();
            // Empate pelo nome: sem isso, os parados trocariam de lugar a cada leitura.
            sorted.sort_by(|a, b| key(b).total_cmp(&key(a)).then_with(|| a.name.cmp(&b.name)));
            sorted.truncate(KEEP);
            sorted
        };
        Top { by_cpu: top(|p| p.cpu), by_memory: top(|p| p.memory) }
    }

    fn snapshot(&mut self) -> Vec<Running> {
        let mut size = 0u32;
        loop {
            let bytes = (self.buffer.len() * 8) as u32;
            let status =
                unsafe { NtQuerySystemInformation(SystemProcessInformation, self.buffer.as_mut_ptr().cast(), bytes, &mut size) };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                // Folga para os processos que nascerem entre as duas chamadas.
                self.buffer.resize(size as usize / 8 + 8192, 0);
                continue;
            }
            if status.is_err() {
                return Vec::new();
            }
            break;
        }
        let mut out = Vec::new();
        let mut at = 0usize;
        loop {
            let info = unsafe { &*self.buffer.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_PROCESS_INFORMATION>() };
            let id = info.UniqueProcessId.0 as usize;
            // O id 0 é o tempo ocioso, não um programa.
            if id != 0 {
                let name = unsafe {
                    match info.ImageName.Buffer.is_null() {
                        true => String::new(),
                        false => String::from_utf16_lossy(std::slice::from_raw_parts(info.ImageName.Buffer.0, info.ImageName.Length as usize / 2)),
                    }
                };
                // Reserved1: memória privada em uso, 16 bytes de contadores, criação, tempo de usuário
                // e tempo de núcleo (a mesma ordem desde o Windows Vista).
                let field = |i: usize| i64::from_ne_bytes(info.Reserved1[i * 8..i * 8 + 8].try_into().unwrap_or_default());
                if !name.is_empty() && !WINDOWS_ITSELF.contains(&name.as_str()) {
                    out.push(Running { id, name: program_name(&name), time: field(4) + field(5), memory: field(0) as f64 });
                }
            }
            if info.NextEntryOffset == 0 {
                return out;
            }
            at += info.NextEntryOffset as usize;
        }
    }
}

struct Running {
    id: usize,
    name: String,
    /// Tempo de processador, em unidades de 100 ns.
    time: i64,
    memory: f64,
}

fn program_name(file: &str) -> String {
    let cut = file.len().saturating_sub(4);
    match file.get(cut..) {
        Some(end) if end.eq_ignore_ascii_case(".exe") => file[..cut].to_string(),
        _ => file.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_this_test_running() {
        let mut reader = Reader::default();
        let list = reader.snapshot();
        let me = list.iter().find(|p| p.id == std::process::id() as usize).expect("o próprio teste");
        assert!(me.memory > 0.0 && me.name.starts_with("kage_engine"), "{} {}", me.name, me.memory);
        reader.read();
        let started = Instant::now();
        let top = reader.read();
        assert_eq!((top.by_cpu.len(), top.by_memory.len()), (KEEP, KEEP));
        assert!(top.by_memory[0].memory >= top.by_memory[1].memory);
        println!("{} processos em {:?}: {:?}", list.len(), started.elapsed(), &top.by_memory[..3]);
    }

    #[test]
    fn program_names_lose_the_extension() {
        assert_eq!(program_name("chrome.EXE"), "chrome");
        assert_eq!((program_name("Registry"), program_name("é")), ("Registry".into(), "é".into()));
    }
}
