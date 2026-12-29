//! Sonda da volta da pausa: toca, pausa, solta o decodificador e volta, lendo da GPU cada quadro
//! que iria para a tela. Precisa de placa de vídeo e de um vídeo com contador (ver
//! `tools/video-de-teste.sh`), por isso fica fora da bateria normal:
//! `KAGE_PROBE_VIDEO=... cargo test -p kage-engine resume_probe -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::MFVideoNormalizedRect;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP};
use windows_core::w;

use crate::gpu::Gpu;
use crate::media::{Source, VideoSource};
use crate::surface::Surface;
use crate::{FitMode, layout};

fn texture(gpu: &Gpu, w: u32, h: u32, staging: bool) -> ID3D11Texture2D {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if staging { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        BindFlags: if staging { 0 } else { (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32 },
        CPUAccessFlags: if staging { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        ..Default::default()
    };
    let mut out = None;
    unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut out)) }.unwrap();
    out.unwrap()
}

/// Verde de cada pixel (basta para a grade e para o contador).
fn read_back(gpu: &Gpu, from: &ID3D11Texture2D, staging: &ID3D11Texture2D, w: usize, h: usize) -> Vec<u8> {
    unsafe {
        let context = gpu.device.GetImmediateContext().unwrap();
        context.CopyResource(staging, from);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), w * 4);
            out.extend(row.iter().skip(1).step_by(4));
        }
        context.Unmap(staging, 0);
        out
    }
}

/// Número do quadro, escrito no vídeo como 10 blocos (branco = 1).
fn counter(img: &[u8], w: usize, p: &layout::Placement) -> u32 {
    let (tw, th) = ((p.target.right - p.target.left) as f64, (p.target.bottom - p.target.top) as f64);
    let y = p.target.top as usize + (th / 2.0) as usize;
    (0..10)
        .map(|k| {
            let x = p.target.left as usize + ((0.13 + 0.08 * k as f64) * tw) as usize;
            u32::from(img[y * w + x] > 128) << k
        })
        .sum()
}

/// Maior diferença fora da faixa do contador: a grade é fixa, então qualquer coisa além de
/// arredondamento é a imagem saindo do lugar.
fn grid_shift(img: &[u8], reference: &[u8], w: usize, h: usize) -> u8 {
    let band = (h as f64 * 0.42) as usize..(h as f64 * 0.58) as usize;
    (0..h).filter(|y| !band.contains(y)).flat_map(|y| y * w..(y + 1) * w).map(|i| img[i].abs_diff(reference[i])).max().unwrap()
}

/// Janela escondida no lugar da camada atrás dos ícones, para montar telas fora da área de trabalho.
fn hidden_parent() -> HWND {
    unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 8, 8, None, None, None, None) }.unwrap()
}

/// Quantos pixels escuros há antes da imagem em cada lado: (esquerda, topo, direita, base).
fn margins(img: &[u8], w: usize, h: usize) -> (usize, usize, usize, usize) {
    let lit = |i: usize| img[i] > 100;
    let (mx, my) = (w / 2 + w / 40, h / 2 + h / 40);
    (
        (0..w).position(|x| lit(my * w + x)).unwrap_or(w),
        (0..h).position(|y| lit(y * w + mx)).unwrap_or(h),
        (0..w).position(|x| lit(my * w + w - 1 - x)).unwrap_or(w),
        (0..h).position(|y| lit((h - 1 - y) * w + mx)).unwrap_or(h),
    )
}

/// Mídia toda branca: qualquer faixa escura na tela é sobra do encaixe.
#[test]
#[ignore = "precisa de placa de vídeo e de um vídeo ou imagem toda branca em KAGE_PROBE_WHITE"]
fn every_mode_covers_what_it_should() {
    let file = PathBuf::from(std::env::var_os("KAGE_PROBE_WHITE").expect("KAGE_PROBE_WHITE"));
    let mut problems = Vec::new();
    crate::with_media_foundation(|| {
        let gpu = Gpu::new()?;
        let parent = hidden_parent();
        let mut source = Source::open(&gpu, &file)?;
        crate::wait_until_ready(&[&source], &mut || {})?;
        let size = source.size().unwrap();
        if let Source::Video(video) = &mut source {
            video.set_playing(&gpu, true)?;
            while !video.tick()? {
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        let warm = kage_core::Look { brightness: 90.0, ..Default::default() };
        for (w, h) in [(2560u32, 1440u32), (1920, 1080), (1920, 1200), (3440, 1440), (1080, 1920), (1366, 768)] {
            let rect = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
            let monitor = crate::monitors::Monitor { number: 1, device_name: String::new(), id: String::new(), rect, primary: true };
            let (target, staging) = (texture(&gpu, w, h, false), texture(&gpu, w, h, true));
            for mode in [FitMode::Fill, FitMode::Fit, FitMode::Stretch] {
                for look in [kage_core::Look::default(), warm] {
                    let mut screen = Surface::new(&gpu, parent, &monitor, 0)?;
                    screen.set_colors(&gpu, &look)?;
                    let place = layout::clip(&layout::place(size, rect, mode), rect).unwrap();
                    screen.set_placement(Some(place), size);
                    match &source {
                        Source::Video(video) => screen.compose_video(&gpu, video.player().unwrap(), &target)?,
                        Source::Still(img) => screen.compose_bitmap(&gpu, Some(&img.bitmap), img.size, &target)?,
                        Source::Gif(gif) => screen.compose_bitmap(&gpu, Some(&gif.bitmap), gif.size, &target)?,
                        Source::Web(_) => panic!("KAGE_PROBE_WHITE precisa ser um arquivo"),
                    }
                    let got = margins(&read_back(&gpu, &target, &staging, w as usize, h as usize), w as usize, h as usize);
                    let t = place.target;
                    let wanted = (t.left as usize, t.top as usize, (w as i32 - t.right) as usize, (h as i32 - t.bottom) as usize);
                    let colors = if look == warm { "com ajuste de cor" } else { "sem ajuste" };
                    println!("{size:?} em {w}x{h} {mode:?} {colors}: sobras {got:?}, esperado {wanted:?}");
                    if got != wanted {
                        problems.push(format!("{size:?} em {w}x{h} {mode:?} {colors}: {got:?} em vez de {wanted:?}"));
                    }
                }
            }
        }
        unsafe { DestroyWindow(parent)? };
        Ok(())
    })
    .unwrap();
    assert!(problems.is_empty(), "sobrou ou faltou imagem:\n{}", problems.join("\n"));
}

#[test]
#[ignore = "precisa de placa de vídeo e do vídeo de teste em KAGE_PROBE_VIDEO"]
fn coming_back_from_pause_never_jumps() {
    let file = PathBuf::from(std::env::var_os("KAGE_PROBE_VIDEO").expect("KAGE_PROBE_VIDEO"));
    let mut problems = Vec::new();
    crate::with_media_foundation(|| {
        let gpu = Gpu::new()?;
        for (w, h) in [(2560u32, 1440u32), (1920, 1080), (1920, 1200), (3440, 1440), (1080, 1920)] {
            let monitor = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
            let mut source = Source::open(&gpu, &file)?;
            crate::wait_until_ready(&[&source], &mut || {})?;
            let place = layout::place(source.size().unwrap(), monitor, FitMode::Fit);
            let full = MFVideoNormalizedRect { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };
            let (target, staging) = (texture(&gpu, w, h, false), texture(&gpu, w, h, true));
            let Source::Video(video) = &mut source else { panic!("não é vídeo") };
            let (uw, uh) = (w as usize, h as usize);

            let run = |video: &mut VideoSource, how_long: u64, max: usize| {
                let started = Instant::now();
                let mut out = Vec::new();
                while started.elapsed() < Duration::from_millis(how_long) && out.len() < max {
                    crate::pump_messages();
                    if video.tick().unwrap() {
                        let ms = started.elapsed().as_millis();
                        video.player().unwrap().transfer(&target, &full, &place.target).unwrap();
                        out.push((ms, read_back(&gpu, &target, &staging, uw, uh)));
                    }
                    std::thread::sleep(Duration::from_millis(3));
                }
                out
            };
            video.set_playing(&gpu, true)?;
            let mut last = run(video, 900, usize::MAX).pop().unwrap().1;
            let reference = last.clone();
            // Pausa curta, pausa longa (decodificador solto) e coberto de novo no meio da reabertura.
            for (what, release, interrupted) in [("curta", false, false), ("longa", true, false), ("interrompida", true, true)] {
                video.set_playing(&gpu, false)?;
                std::thread::sleep(Duration::from_millis(120));
                if release {
                    assert!(video.release());
                    gpu.trim();
                }
                if interrupted {
                    video.set_playing(&gpu, true)?;
                    let _ = video.tick()?;
                    video.set_playing(&gpu, false)?;
                    assert!(video.release());
                }
                video.set_playing(&gpu, true)?;
                let before = counter(&last, uw, &place);
                let frames = run(video, 2500, 6);
                let seen: Vec<u32> = frames.iter().map(|(_, f)| counter(f, uw, &place)).collect();
                let shift = frames.iter().map(|(_, f)| grid_shift(f, &reference, uw, uh)).max().unwrap_or(255);
                println!("{w}x{h} pausa {what}: parou no {before}, voltou {seen:?}, primeiro em {} ms, grade {shift}", frames.first().map_or(0, |f| f.0));
                let first = seen.first().copied().unwrap_or(u32::MAX);
                // Na pausa curta o vídeo ainda anda enquanto a sonda lê o último quadro da GPU. Na
                // longa tem de voltar no mesmo quadro que ficou na tela.
                let ahead = if release { 0 } else { 10 };
                let back = seen.windows(2).any(|s| s[1] < s[0] && s[1] > 10);
                let wrapped = first < 10 && before > 40;
                if !((before..=before + ahead).contains(&first) || wrapped) || back || shift > 4 {
                    problems.push(format!("{w}x{h} pausa {what}: {before} -> {seen:?}, grade {shift}"));
                }
                last = frames.last().map(|f| f.1.clone()).unwrap_or(last);
            }
            // Fora da tela, o arquivo tem de ficar livre para a janela devolvê-lo ou jogá-lo fora.
            assert!(!kage_core::library::wait_until_free(&file, Duration::ZERO), "tocando, está em uso");
            drop(source);
            let waiting = Instant::now();
            assert!(kage_core::library::wait_until_free(&file, Duration::from_secs(10)), "o vídeo não foi solto");
            println!("{w}x{h} arquivo livre em {} ms", waiting.elapsed().as_millis());
        }
        Ok(())
    })
    .unwrap();
    assert!(problems.is_empty(), "a volta pulou:\n{}", problems.join("\n"));
}

/// O volume chega ao Media Engine e volta depois de o decodificador ser solto. O vídeo de teste não
/// tem trilha de som: nada toca.
#[test]
#[ignore = "precisa de placa de vídeo e do vídeo de teste em KAGE_PROBE_VIDEO"]
fn volume_survives_a_released_decoder() {
    let file = PathBuf::from(std::env::var_os("KAGE_PROBE_VIDEO").expect("KAGE_PROBE_VIDEO"));
    crate::with_media_foundation(|| {
        let gpu = Gpu::new()?;
        let mut source = Source::open(&gpu, &file)?;
        crate::wait_until_ready(&[&source], &mut || {})?;
        let Source::Video(video) = &mut source else { panic!("não é vídeo") };
        let next_frame = |video: &mut VideoSource| {
            while !video.tick().unwrap() {
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        video.set_playing(&gpu, true)?;
        next_frame(video);
        assert!(video.player().unwrap().sound().0, "sem volume, abre mudo");
        video.volume = 0.25;
        next_frame(video);
        assert_eq!(video.player().unwrap().sound(), (false, 0.25));
        video.set_playing(&gpu, false)?;
        assert!(video.release());
        video.set_playing(&gpu, true)?;
        let _ = video.tick()?;
        assert!(video.player().unwrap().sound().0, "mudo até chegar ao ponto em que parou");
        next_frame(video);
        next_frame(video);
        assert_eq!(video.player().unwrap().sound(), (false, 0.25));
        video.silence();
        assert!(video.player().unwrap().sound().0);
        Ok(())
    })
    .unwrap();
}

/// "Reiniciar ao desbloquear": o vídeo volta ao primeiro quadro sem mostrar antes o ponto em que parou.
#[test]
#[ignore = "precisa de placa de vídeo e do vídeo de teste em KAGE_PROBE_VIDEO"]
fn starting_over_shows_the_beginning() {
    let file = PathBuf::from(std::env::var_os("KAGE_PROBE_VIDEO").expect("KAGE_PROBE_VIDEO"));
    let (w, h) = (1280u32, 720u32);
    let mut problems = Vec::new();
    crate::with_media_foundation(|| {
        let gpu = Gpu::new()?;
        let (target, staging) = (texture(&gpu, w, h, false), texture(&gpu, w, h, true));
        let place = layout::place((16, 9), RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, FitMode::Fit);
        let full = MFVideoNormalizedRect { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };
        let run = |video: &mut VideoSource, how_long: u64| {
            let started = Instant::now();
            let mut seen = Vec::new();
            while started.elapsed() < Duration::from_millis(how_long) {
                crate::pump_messages();
                if video.tick().unwrap() {
                    video.player().unwrap().transfer(&target, &full, &place.target).unwrap();
                    seen.push(counter(&read_back(&gpu, &target, &staging, w as usize, h as usize), w as usize, &place));
                }
                std::thread::sleep(Duration::from_millis(3));
            }
            seen
        };
        for what in ["pausado", "tocando", "solto", "reabrindo", "pausado e depois solto"] {
            let mut source = Source::open(&gpu, &file)?;
            crate::wait_until_ready(&[&source], &mut || {})?;
            let Source::Video(video) = &mut source else { panic!("não é vídeo") };
            video.set_playing(&gpu, true)?;
            let before = run(video, 1500).pop().unwrap();
            if what != "tocando" {
                video.set_playing(&gpu, false)?;
                std::thread::sleep(Duration::from_millis(120));
            }
            if what == "solto" || what == "reabrindo" {
                assert!(video.release());
            }
            if what == "reabrindo" {
                video.set_playing(&gpu, true)?;
                let _ = video.tick()?;
                video.set_playing(&gpu, false)?;
            }
            video.restart();
            if what == "pausado e depois solto" {
                assert!(video.release());
            }
            assert_eq!(video.resume_position(), 0.0);
            video.set_playing(&gpu, true)?;
            let mut seen = run(video, 1200);
            println!("{what}: estava no {before}, voltou {seen:?}");
            // Tocando, o quadro seguinte ao da tela pode sair antes de o salto valer. Na volta do
            // bloqueio não acontece: ali o vídeo está sempre pausado.
            if what == "tocando" && seen.first().is_some_and(|f| (before..before + 5).contains(f)) {
                seen.remove(0);
            }
            if seen.is_empty() || seen[0] > 10 || seen.windows(2).any(|s| s[1] < s[0]) {
                problems.push(format!("{what}: {before} -> {seen:?}"));
            }
        }
        Ok(())
    })
    .unwrap();
    assert!(problems.is_empty(), "não voltou direto ao começo:\n{}", problems.join("\n"));
}
