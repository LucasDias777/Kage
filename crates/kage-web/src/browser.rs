//! O WebView2: abre, tranca o que uma página desconhecida poderia fazer no PC e conta o que acontece nela.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use kage_core::web::{Failure, Order};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::System::DispatcherQueueController;
use windows::UI::Composition::{Compositor, ContainerVisual};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HWND, RECT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW,
    QS_ALLINPUT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};
use windows_numerics::Vector2;

use crate::page::{Note, PAINTED, PLAYER, Playback, Target};

/// O vídeo mudo e o player do YouTube começam sem ninguém clicar.
///
/// `DelegatedCompositing`: com ela o Chromium entrega o vídeo direto ao Windows, numa camada que a captura de um
/// visual às vezes não recebe, e a página fica preta com o vídeo andando.
///
/// `HardwareMediaKeyHandling`: as teclas de mídia do teclado e o "tocando agora" do Windows são da música da
/// pessoa, e não do wallpaper.
const ARGUMENTS: &str =
    "--autoplay-policy=no-user-gesture-required --disable-features=DelegatedCompositing,HardwareMediaKeyHandling";

/// Fora de todos os monitores: o Windows não deixa a área de trabalho chegar a este ponto.
const AWAY: i32 = -32_000;

/// Por que não deu: o tipo e o detalhe para o registro.
pub type Fault = (Failure, String);

/// O que acontece, para o laço principal decidir. Os avisos do WebView2 só mandam um destes: agir dentro deles
/// chamaria o navegador no meio de uma chamada dele.
#[derive(Debug)]
pub enum Event {
    Order(Order),
    /// A entrada fechou ou o motor saiu.
    Gone,
    /// Um documento novo começou a aparecer.
    Started,
    /// A página não abriu.
    Failed(Fault),
    /// Já há o que mostrar. O número é o do pedido.
    Painted(u32),
    Title(String),
    Note(Note),
    /// O que tocava parou; no YouTube, em que segundo.
    Rested(Option<f64>),
    /// A suspensão deu certo ou não.
    Suspended(bool),
    /// Caiu só a página.
    PageFell(String),
    /// Caiu o navegador inteiro.
    BrowserFell(String),
    /// O primeiro quadro de um tamanho saiu.
    Shown,
    CaptureLost(String),
}

pub struct Browser {
    target: Target,
    events: Sender<Event>,
    environment: ICoreWebView2Environment,
    controller: ICoreWebView2Controller,
    web: ICoreWebView2,
    visual: ContainerVisual,
    /// As páginas dentro da página, para o volume e a pausa chegarem nelas.
    frames: Rc<RefCell<Vec<ICoreWebView2Frame2>>>,
    script: Rc<RefCell<Option<String>>>,
    asked: Cell<u32>,
    window: HWND,
    // Os dois precisam durar tanto quanto o visual.
    _compositor: Compositor,
    _queue: DispatcherQueueController,
}

impl Browser {
    /// Abre o navegador na linha de execução atual, que passa a ser a dele, e já manda abrir a página.
    pub fn open(target: Target, folder: &Path, size: (u32, u32), playback: Playback, events: Sender<Event>) -> std::result::Result<Self, Fault> {
        if kage_core::web::runtime_version().is_none() {
            return Err((Failure::NoRuntime, "o WebView2 não está instalado".into()));
        }
        Self::start(target, folder, size, playback, events).map_err(|e| match e {
            Error::WindowsError(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => (Failure::NoRuntime, e.to_string()),
            e => (Failure::Crashed, format!("o navegador não abriu: {e}")),
        })
    }

    fn start(target: Target, folder: &Path, size: (u32, u32), playback: Playback, events: Sender<Event>) -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?;
            // O WebView2 pede uma janela dona, que nunca aparece: a página é desenhada só no visual. Mas ele põe na
            // mesma posição uma janela dele, transparente e do tamanho da página, que o Windows considera à vista (e
            // escondê-la para o desenho). Longe de qualquer monitor, ela não conta como algo na frente do wallpaper.
            let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let window = CreateWindowExW(style, w!("Static"), w!("Kage (página)"), WS_POPUP, AWAY, AWAY, 1, 1, None, None, None, None)?;
            let compositor = Compositor::new()?;
            let visual = compositor.CreateContainerVisual()?;

            let environment = environment(folder)?;
            let composition = composition(&environment, window)?;
            composition.SetRootVisualTarget(&visual)?;
            let controller: ICoreWebView2Controller = composition.cast()?;
            let web = controller.CoreWebView2()?;
            let browser = Self {
                target,
                events,
                environment,
                controller,
                web,
                visual,
                frames: Rc::default(),
                script: Rc::default(),
                asked: Cell::new(0),
                window,
                _compositor: compositor,
                _queue: queue,
            };
            browser.size(size)?;
            browser.harden()?;
            browser.listen()?;
            browser.web.cast::<ICoreWebView2_8>()?.SetIsMuted(playback.level <= 0.0)?;
            if let Some(script) = browser.target.injected(playback) {
                let (kept, web) = (browser.script.clone(), browser.web.clone());
                AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
                    Box::new(move |done| Ok(web.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &done)?)),
                    Box::new(move |code, id| {
                        code?;
                        kept.replace(Some(id));
                        Ok(())
                    }),
                )?;
            }
            if let Some(html) = browser.target.html(playback) {
                browser.serve(html)?;
            }
            // Ninguém rola um wallpaper. Só se sabe se deu depois, e sem isto a página ainda serve.
            let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|code, _| {
                code.inspect_err(|e| eprintln!("a barra de rolagem fica à vista: {e}"))
            }));
            browser.web.CallDevToolsProtocolMethod(w!("Emulation.setScrollbarsHidden"), w!(r#"{"hidden":true}"#), &done)?;
            // Com a janela dona escondida, a página se acha escondida até alguém dizer o contrário.
            browser.controller.SetIsVisible(true)?;
            browser.web.Navigate(&HSTRING::from(browser.target.url()))?;
            Ok(browser)
        }
    }

    /// O que a captura fotografa.
    pub fn picture(&self) -> windows_core::Result<GraphicsCaptureItem> {
        GraphicsCaptureItem::CreateFromVisual(&self.visual)
    }

    /// O tamanho em pixels, sem a escala do Windows.
    pub fn size(&self, (width, height): (u32, u32)) -> windows_core::Result<()> {
        unsafe {
            self.visual.SetSize(Vector2 { X: width as f32, Y: height as f32 })?;
            let scale: ICoreWebView2Controller3 = self.controller.cast()?;
            scale.SetShouldDetectMonitorScaleChanges(false)?;
            scale.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
            scale.SetRasterizationScale(1.0)?;
            self.controller.SetBounds(RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 })
        }
    }

    /// Tudo o que uma página desconhecida não pode: avisos, menus, senhas e objetos do programa. O SmartScreen
    /// continua ligado, que é o padrão.
    fn harden(&self) -> windows_core::Result<()> {
        unsafe {
            let settings = self.web.Settings()?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetIsBuiltInErrorPageEnabled(false)?;
            // Só a nossa página do YouTube fala com o Kage.
            settings.SetIsWebMessageEnabled(self.target.is_youtube())?;
            settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
            let forms: ICoreWebView2Settings4 = settings.cast()?;
            forms.SetIsPasswordAutosaveEnabled(false)?;
            forms.SetIsGeneralAutofillEnabled(false)?;
            settings.cast::<ICoreWebView2Settings5>()?.SetIsPinchZoomEnabled(false)?;
            settings.cast::<ICoreWebView2Settings6>()?.SetIsSwipeNavigationEnabled(false)?;
            self.controller.cast::<ICoreWebView2Controller4>()?.SetAllowExternalDrop(false)
        }
    }

    fn listen(&self) -> windows_core::Result<()> {
        let mut token = 0;
        let web = &self.web;
        let send = |events: &Sender<Event>, event| {
            let _ = events.send(event);
        };
        unsafe {
            let target = self.target.clone();
            let going = NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let url = text(|t| args.Uri(t));
                if !target.may_go(&url) {
                    // Só o começo: o endereço inteiro pode trazer algo da pessoa.
                    eprintln!("navegação recusada: {}:", url.split(':').next().unwrap_or_default());
                    args.SetCancel(true)?;
                }
                Ok(())
            }));
            web.add_NavigationStarting(&going, &mut token)?;

            let (events, blank) = (self.events.clone(), Rc::new(Cell::new(false)));
            let error_page = blank.clone();
            let loading = ContentLoadingEventHandler::create(Box::new(move |_, args| {
                let mut error = BOOL::default();
                if let Some(args) = args {
                    args.IsErrorPage(&mut error)?;
                }
                error_page.set(error.as_bool());
                if !error.as_bool() {
                    send(&events, Event::Started);
                }
                Ok(())
            }));
            web.add_ContentLoading(&loading, &mut token)?;

            let events = self.events.clone();
            let done = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let (mut fine, mut why, mut http) = (BOOL::default(), COREWEBVIEW2_WEB_ERROR_STATUS::default(), 0);
                args.IsSuccess(&mut fine)?;
                args.WebErrorStatus(&mut why)?;
                args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?.HttpStatusCode(&mut http)?;
                // Um site que responde 404 com uma página dele é uma página: mostra-se. Cancelada foi trocada por
                // outra navegação ou recusada por nós.
                if !fine.as_bool() && why != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED && (http == 0 || blank.get()) {
                    send(&events, Event::Failed((Failure::Network, format!("a página não abriu (motivo {}, resposta {http})", why.0))));
                }
                Ok(())
            }));
            web.add_NavigationCompleted(&done, &mut token)?;

            let events = self.events.clone();
            let titled = DocumentTitleChangedEventHandler::create(Box::new(move |web, _| {
                if let Some(web) = web {
                    send(&events, Event::Title(text(|t| web.DocumentTitle(t))));
                }
                Ok(())
            }));
            web.add_DocumentTitleChanged(&titled, &mut token)?;

            let events = self.events.clone();
            let message = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                if text(|t| args.Source(t)) == PLAYER
                    && let Ok(note) = serde_json::from_str(&text(|t| args.WebMessageAsJson(t)))
                {
                    send(&events, Event::Note(note));
                }
                Ok(())
            }));
            web.add_WebMessageReceived(&message, &mut token)?;

            let (events, youtube) = (self.events.clone(), self.target.is_youtube());
            let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                args.ProcessFailedKind(&mut kind)?;
                let detail = format!("processo do navegador caiu (tipo {})", kind.0);
                match kind {
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => send(&events, Event::BrowserFell(detail)),
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => send(&events, Event::PageFell(detail)),
                    // No YouTube, a página de dentro é o player.
                    COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED if youtube => send(&events, Event::PageFell(detail)),
                    // Os outros (placa de vídeo, som, rede) o navegador reabre sozinho.
                    _ => eprintln!("{detail}"),
                }
                Ok(())
            }));
            web.add_ProcessFailed(&failed, &mut token)?;
        }
        self.refuse()?;
        self.follow_frames()
    }

    /// Recusa tudo que abriria uma janela, um programa ou um pedido na tela da pessoa.
    fn refuse(&self) -> windows_core::Result<()> {
        let mut token = 0;
        let web = &self.web;
        unsafe {
            let window = NewWindowRequestedEventHandler::create(Box::new(|_, args| args.map_or(Ok(()), |a| a.SetHandled(true))));
            web.add_NewWindowRequested(&window, &mut token)?;

            let permission = PermissionRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?.SetSavesInProfile(false)
            }));
            web.add_PermissionRequested(&permission, &mut token)?;

            // Com os avisos desligados, só o "quer mesmo sair?" precisa de resposta, para a página poder recarregar.
            let dialog = ScriptDialogOpeningEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND::default();
                args.Kind(&mut kind)?;
                if kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD { args.Accept() } else { Ok(()) }
            }));
            web.add_ScriptDialogOpening(&dialog, &mut token)?;

            let download = DownloadStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetCancel(true)?;
                args.SetHandled(true)
            }));
            web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(&download, &mut token)?;

            let certificate = ClientCertificateRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetCancel(true)?;
                args.SetHandled(true)
            }));
            web.cast::<ICoreWebView2_5>()?.add_ClientCertificateRequested(&certificate, &mut token)?;

            let password = BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| args.map_or(Ok(()), |a| a.SetCancel(true))));
            web.cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(&password, &mut token)?;

            let program = LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| args.map_or(Ok(()), |a| a.SetCancel(true))));
            web.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(&program, &mut token)?;

            // Mais nova que as outras: um WebView2 antigo não a tem, e nele a permissão negada já barra.
            if let Ok(web) = web.cast::<ICoreWebView2_27>() {
                let screen = ScreenCaptureStartingEventHandler::create(Box::new(|_, args| {
                    let Some(args) = args else { return Ok(()) };
                    args.SetCancel(true)?;
                    args.SetHandled(true)
                }));
                web.add_ScreenCaptureStarting(&screen, &mut token)?;
            }
        }
        Ok(())
    }

    fn follow_frames(&self) -> windows_core::Result<()> {
        let frames = self.frames.clone();
        let created = FrameCreatedEventHandler::create(Box::new(move |_, args| {
            args.map_or(Ok(()), |args| follow(&frames, unsafe { args.Frame() }?))
        }));
        unsafe { self.web.cast::<ICoreWebView2_4>()?.add_FrameCreated(&created, &mut 0) }
    }

    /// Responde o endereço da nossa página com ela, sem gravar arquivo e sem ir à rede.
    fn serve(&self, html: String) -> windows_core::Result<()> {
        let environment = self.environment.clone();
        let asked = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            unsafe {
                let body = SHCreateMemStream(Some(html.as_bytes()));
                let headers = w!("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store");
                args.SetResponse(&environment.CreateWebResourceResponse(body.as_ref(), 200, w!("OK"), headers)?)
            }
        }));
        unsafe {
            self.web.add_WebResourceRequested(&asked, &mut 0)?;
            self.web.AddWebResourceRequestedFilter(&HSTRING::from(format!("{PLAYER}*")), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
        }
    }

    /// Avisa com [`Event::Painted`] quando houver o que mostrar, com o número que devolve.
    pub fn ask_painted(&self) -> windows_core::Result<u32> {
        let number = self.asked.get().wrapping_add(1);
        self.asked.set(number);
        let events = self.events.clone();
        let answer = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |code, answer| {
            // A página trocou antes de responder: a nova recebe a própria pergunta.
            if code.is_ok() && answer.contains(r#""value":true"#) {
                let _ = events.send(Event::Painted(number));
            }
            Ok(())
        }));
        let ask = serde_json::json!({ "expression": PAINTED, "awaitPromise": true, "returnByValue": true }).to_string();
        unsafe { self.web.CallDevToolsProtocolMethod(w!("Runtime.evaluate"), &HSTRING::from(ask), &answer)? };
        Ok(number)
    }

    /// Volume e velocidade, na página aberta e nas próximas que ela abrir.
    pub fn apply(&self, playback: Playback) -> windows_core::Result<()> {
        unsafe {
            self.web.cast::<ICoreWebView2_8>()?.SetIsMuted(playback.level <= 0.0)?;
            if let Some(script) = self.target.injected(playback) {
                if let Some(old) = self.script.take() {
                    self.web.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old))?;
                }
                let (kept, web) = (self.script.clone(), self.web.clone());
                let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |code, id| {
                    code?;
                    // Dois pedidos seguidos: fica só o último.
                    if let Some(old) = kept.replace(Some(id)) {
                        web.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old))?;
                    }
                    Ok(())
                }));
                self.web.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &done)?;
            }
        }
        self.everywhere(&self.target.apply(playback))
    }

    /// Pausa o que toca. Responde com [`Event::Rested`].
    /// Se sai algum som da página, na altura que for.
    pub fn is_heard(&self) -> bool {
        let mut playing = BOOL::default();
        let asked = self.web.cast::<ICoreWebView2_8>().and_then(|web| unsafe { web.IsDocumentPlayingAudio(&mut playing) });
        asked.is_ok() && playing.as_bool()
    }

    pub fn rest(&self) -> windows_core::Result<()> {
        let script = self.target.rest();
        self.inside(&script)?;
        let events = self.events.clone();
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, answer| {
            let _ = events.send(Event::Rested(answer.parse().ok()));
            Ok(())
        }));
        unsafe { self.web.ExecuteScript(&HSTRING::from(script), &done) }
    }

    /// Para o navegador. Responde com [`Event::Suspended`].
    pub fn suspend(&self) -> windows_core::Result<()> {
        let events = self.events.clone();
        let done = TrySuspendCompletedHandler::create(Box::new(move |code, slept| {
            let _ = events.send(Event::Suspended(code.is_ok() && slept));
            Ok(())
        }));
        unsafe {
            self.controller.SetIsVisible(false)?;
            self.web.cast::<ICoreWebView2_3>()?.TrySuspend(&done)
        }
    }

    pub fn wake(&self) -> windows_core::Result<()> {
        unsafe {
            self.web.cast::<ICoreWebView2_3>()?.Resume()?;
            self.controller.SetIsVisible(true)?;
        }
        self.everywhere(&self.target.wake())
    }

    /// Volta ao começo: o vídeo, ou a página recarregada.
    pub fn restart(&self) -> windows_core::Result<()> {
        if self.target.is_youtube() { self.everywhere("kage.restart()") } else { self.reload() }
    }

    pub fn reload(&self) -> windows_core::Result<()> {
        unsafe { self.web.Reload() }
    }

    /// Roda na página e nas que estão dentro dela.
    fn everywhere(&self, script: &str) -> windows_core::Result<()> {
        self.inside(script)?;
        unsafe { self.web.ExecuteScript(&HSTRING::from(script), None) }
    }

    /// Só nas páginas de dentro. No YouTube a de dentro é o player, em que não se mexe.
    fn inside(&self, script: &str) -> windows_core::Result<()> {
        if !self.target.is_youtube() {
            let script = HSTRING::from(script);
            self.frames.borrow_mut().retain(|frame| unsafe {
                let mut gone = BOOL(1);
                // Uma que sumiu no meio do caminho não impede as outras.
                frame.IsDestroyed(&mut gone).is_ok() && !gone.as_bool() && frame.ExecuteScript(&script, None).is_ok()
            });
        }
        Ok(())
    }

    /// Fecha e espera o navegador gravar o que tem de gravar e sair, até `limit`.
    pub fn close(self, limit: Duration) {
        let (tx, rx) = channel();
        let mut waiting = false;
        unsafe {
            if let Ok(environment) = self.environment.cast::<ICoreWebView2Environment5>() {
                let done = BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
                    let _ = tx.send(());
                    Ok(())
                }));
                waiting = environment.add_BrowserProcessExited(&done, &mut 0).is_ok();
            }
            let _ = self.controller.Close();
            let until = Instant::now() + limit;
            while waiting && rx.try_recv().is_err() && Instant::now() < until {
                pump(until.saturating_duration_since(Instant::now()));
            }
            let _ = DestroyWindow(self.window);
        }
    }
}

/// Guarda a página de dentro e as que ela abrir.
fn follow(frames: &Rc<RefCell<Vec<ICoreWebView2Frame2>>>, frame: ICoreWebView2Frame) -> windows_core::Result<()> {
    frames.borrow_mut().push(frame.cast()?);
    // Um WebView2 mais antigo só conta as do primeiro nível.
    if let Ok(frame) = frame.cast::<ICoreWebView2Frame7>() {
        let frames = frames.clone();
        let created = FrameChildFrameCreatedEventHandler::create(Box::new(move |_, args| {
            args.map_or(Ok(()), |args| follow(&frames, unsafe { args.Frame() }?))
        }));
        unsafe { frame.add_FrameCreated(&created, &mut 0)? };
    }
    Ok(())
}

fn environment(folder: &Path) -> Result<ICoreWebView2Environment> {
    let options = CoreWebView2EnvironmentOptions::default();
    unsafe { options.set_additional_browser_arguments(ARGUMENTS.into()) };
    let (folder, options): (_, ICoreWebView2EnvironmentOptions) = (HSTRING::from(folder.as_os_str()), options.into());
    let (tx, rx) = channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |done| unsafe { Ok(CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, &options, &done)?) }),
        Box::new(move |code, made| code.map(|_| drop(tx.send(made)))),
    )?;
    created(rx)
}

fn composition(environment: &ICoreWebView2Environment, window: HWND) -> Result<ICoreWebView2CompositionController> {
    let environment: ICoreWebView2Environment3 = environment.cast()?;
    let (tx, rx) = channel();
    CreateCoreWebView2CompositionControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |done| unsafe { Ok(environment.CreateCoreWebView2CompositionController(window, &done)?) }),
        Box::new(move |code, made| code.map(|_| drop(tx.send(made)))),
    )?;
    created(rx)
}

fn created<T>(rx: Receiver<Option<T>>) -> Result<T> {
    rx.try_recv().ok().flatten().ok_or_else(|| Error::CallbackError("o WebView2 não devolveu nada".into()))
}

/// Lê um texto que o WebView2 devolve por ponteiro. Vazio se ele não o deu.
fn text(get: impl FnOnce(*mut PWSTR) -> windows_core::Result<()>) -> String {
    let mut text = PWSTR::null();
    let _ = get(&mut text);
    take_pwstr(text)
}

/// Atende as mensagens da linha de execução, esperando até `limit` pela primeira.
pub fn pump(limit: Duration) {
    unsafe {
        // Um milissegundo a mais, senão o prazo que falta "zero" vira uma volta sem espera.
        let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1).saturating_add(1);
        MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}
