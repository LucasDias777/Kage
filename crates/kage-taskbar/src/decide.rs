//! Qual aparência vale em cada monitor. Sem Windows aqui dentro: recebe o que está aberto e decide.
//!
//! A primeira situação ligada que servir vence: economia de bateria, Visão de tarefas, espiar a área de
//! trabalho, Iniciar, pesquisa, janela maximizada, janela aberta e, no fim, a área de trabalho.

use kage_core::{BarLook, BarMode, BarScene, BarScenes, WindowFacts};

/// Uma janela à vista.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    pub id: isize,
    pub monitor: isize,
    pub maximized: bool,
}

/// O que está acontecendo agora.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct World {
    pub battery_saver: bool,
    pub task_view: bool,
    /// O mouse está no botão que espia a área de trabalho.
    pub peek: bool,
    /// Monitor em que o menu Iniciar está aberto.
    pub start: Option<isize>,
    /// Monitor em que a pesquisa está aberta.
    pub search: Option<isize>,
    /// Da frente para trás, sem as ignoradas e as minimizadas.
    pub windows: Vec<Open>,
    /// A janela em foco.
    pub front: isize,
    /// O monitor dela; zero quando é uma janela do próprio Windows ou ignorada. Ela pode não estar em
    /// `windows`: o painel solto de um programa não conta como janela aberta, mas a regra dele vale.
    pub front_monitor: isize,
}

/// A situação e a aparência da barra de um monitor. Sem monitor, é a de todas as barras juntas: vale o que
/// acontece em qualquer um. `facts` descreve uma janela, e só é chamada quando há regra para comparar.
pub fn choose(
    bar: &BarScenes,
    world: &World,
    monitor: Option<isize>,
    facts: impl Fn(isize) -> WindowFacts,
) -> (BarScene, BarLook) {
    let is_here = |at: isize| at != 0 && monitor.is_none_or(|m| m == at);
    let plain = |scene: BarScene| (scene, bar.look(scene));
    if bar.battery_saver.enabled && world.battery_saver {
        return plain(BarScene::BatterySaver);
    }
    if bar.task_view.enabled && world.task_view {
        return plain(BarScene::TaskView);
    }
    if world.peek {
        return plain(BarScene::Desktop);
    }
    if bar.start.enabled && world.start.is_some_and(is_here) {
        return plain(BarScene::Start);
    }
    if bar.search.enabled && world.search.is_some_and(is_here) {
        return plain(BarScene::Search);
    }
    let mut here = world.windows.iter().filter(|w| is_here(w.monitor));
    let top_maximized = here.clone().find(|w| w.maximized);
    if bar.maximized.enabled
        && let Some(window) = top_maximized
    {
        return (BarScene::Maximized, ruled(&bar.maximized, window.id, world.front, &facts));
    }
    if bar.window.enabled && here.next().is_some() {
        // Regra de janela aberta segue o foco; com o foco em outro monitor, vale a aparência geral.
        let focused = is_here(world.front_monitor);
        let look = if focused { ruled(&bar.window, world.front, world.front, &facts) } else { bar.window.look };
        return (BarScene::Window, look);
    }
    plain(BarScene::Desktop)
}

/// A aparência da primeira regra que serve para a janela, ou a da situação.
fn ruled(mode: &BarMode, window: isize, front: isize, facts: &impl Fn(isize) -> WindowFacts) -> BarLook {
    if mode.rules.is_empty() {
        return mode.look;
    }
    let facts = facts(window);
    match mode.rules.iter().find(|r| r.window.matches(&facts)) {
        Some(rule) => rule.unfocused.filter(|_| window != front).unwrap_or(rule.look),
        None => mode.look,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kage_core::{BarRule, BarStyle, WindowBy, WindowMatch};

    const LEFT: isize = 1;
    const RIGHT: isize = 2;

    fn all_on() -> BarScenes {
        let mut bar = BarScenes::default();
        for scene in BarScene::ALL {
            if let Some(mode) = bar.mode_mut(scene) {
                mode.enabled = true;
            }
            bar.look_mut(scene).color.r = scene.index() as u8 + 1;
        }
        bar
    }

    fn open(id: isize, monitor: isize, maximized: bool) -> Open {
        Open { id, monitor, maximized }
    }

    fn nobody(_: isize) -> WindowFacts {
        panic!("sem regra, ninguém precisa saber que janela é")
    }

    fn named(id: isize) -> WindowFacts {
        WindowFacts { program: format!("app{id}.exe"), title: format!("Janela {id}"), class: "App".into() }
    }

    fn rule(program: &str, style: BarStyle) -> BarRule {
        BarRule { window: WindowMatch::typed(WindowBy::Program, program).unwrap(), look: BarLook::of(style), unfocused: None }
    }

    #[test]
    fn the_order_of_the_scenes() {
        let mut bar = all_on();
        let world = World {
            battery_saver: true,
            task_view: true,
            peek: false,
            start: Some(LEFT),
            search: Some(LEFT),
            windows: vec![open(1, LEFT, false), open(2, LEFT, true)],
            front: 1,
            front_monitor: LEFT,
        };
        // Desligando a que venceu, a seguinte assume.
        let mut order = Vec::new();
        loop {
            let (scene, look) = choose(&bar, &world, Some(LEFT), nobody);
            assert_eq!(look, bar.look(scene));
            order.push(scene);
            match bar.mode_mut(scene) {
                Some(mode) => mode.enabled = false,
                None => break,
            }
        }
        use BarScene::*;
        assert_eq!(order, [BatterySaver, TaskView, Start, Search, Maximized, Window, Desktop]);
    }

    #[test]
    fn peeking_shows_the_desktop_look_over_the_windows() {
        let world = World { peek: true, start: Some(LEFT), windows: vec![open(1, LEFT, true)], ..Default::default() };
        assert_eq!(choose(&all_on(), &world, Some(LEFT), nobody).0, BarScene::Desktop);
        let tasks = World { task_view: true, ..world };
        assert_eq!(choose(&all_on(), &tasks, Some(LEFT), nobody).0, BarScene::TaskView);
    }

    #[test]
    fn each_monitor_looks_at_its_own_windows() {
        let world = World { start: Some(RIGHT), windows: vec![open(1, LEFT, true)], front: 1, ..Default::default() };
        let bar = all_on();
        assert_eq!(choose(&bar, &world, Some(LEFT), nobody).0, BarScene::Maximized);
        assert_eq!(choose(&bar, &world, Some(RIGHT), nobody).0, BarScene::Start);
        assert_eq!(choose(&bar, &World::default(), Some(LEFT), nobody).0, BarScene::Desktop);
    }

    #[test]
    fn in_sync_what_happens_in_one_monitor_goes_for_all() {
        let mut bar = all_on();
        let mut world = World { start: Some(RIGHT), windows: vec![open(2, RIGHT, false), open(1, LEFT, true)], front: 2, front_monitor: RIGHT, ..Default::default() };
        assert_eq!(choose(&bar, &world, None, nobody).0, BarScene::Start);
        world.start = None;
        assert_eq!(choose(&bar, &world, None, nobody).0, BarScene::Maximized);
        bar.maximized.enabled = false;
        bar.window.rules = vec![rule("app2", BarStyle::Acrylic)];
        assert_eq!(choose(&bar, &world, None, named), (BarScene::Window, BarLook::of(BarStyle::Acrylic)), "a regra segue o foco");
        world.front_monitor = 0;
        assert_eq!(choose(&bar, &world, None, named).1, bar.window.look, "em foco, uma janela do Windows");
        assert_eq!(choose(&bar, &World::default(), None, nobody).0, BarScene::Desktop);
    }

    #[test]
    fn a_maximized_window_is_also_an_open_window() {
        let mut bar = all_on();
        bar.maximized.enabled = false;
        let world = World { windows: vec![open(1, LEFT, true)], front: 1, ..Default::default() };
        assert_eq!(choose(&bar, &world, Some(LEFT), nobody).0, BarScene::Window);
    }

    #[test]
    fn only_the_maximized_window_on_top_counts_for_the_rules() {
        let mut bar = all_on();
        bar.maximized.rules = vec![rule("app3", BarStyle::Opaque)];
        let world = |windows| World { windows, front: 3, ..Default::default() };
        let above = world(vec![open(3, LEFT, true), open(4, LEFT, true)]);
        assert_eq!(choose(&bar, &above, Some(LEFT), named).1.style, BarStyle::Opaque);
        let below = world(vec![open(4, LEFT, true), open(3, LEFT, true)]);
        assert_eq!(choose(&bar, &below, Some(LEFT), named).1, bar.maximized.look);
        // Uma janela comum por cima não muda quem é a maximizada.
        let covered = world(vec![open(4, LEFT, false), open(3, LEFT, true)]);
        assert_eq!(choose(&bar, &covered, Some(LEFT), named).1.style, BarStyle::Opaque);
    }

    #[test]
    fn open_window_rules_follow_the_focus_on_that_monitor() {
        let mut bar = all_on();
        bar.window.rules = vec![rule("app1", BarStyle::Acrylic), rule("app1", BarStyle::Opaque)];
        let mut world = World { windows: vec![open(1, LEFT, false), open(2, LEFT, false), open(5, RIGHT, false)], front: 1, front_monitor: LEFT, ..Default::default() };
        assert_eq!(choose(&bar, &world, Some(LEFT), named).1.style, BarStyle::Acrylic, "a primeira regra vale");
        assert_eq!(choose(&bar, &world, Some(RIGHT), named).1, bar.window.look, "o foco está no outro monitor");
        world.front = 2;
        assert_eq!(choose(&bar, &world, Some(LEFT), named).1, bar.window.look);
        // O painel solto do programa 1 não é janela que conta, mas é dele.
        world.windows.remove(0);
        world.front = 1;
        assert_eq!(choose(&bar, &world, Some(LEFT), named).1.style, BarStyle::Acrylic);
        world.front_monitor = 0;
        assert_eq!(choose(&bar, &world, Some(LEFT), named).1, bar.window.look, "ignorada ou do Windows");
    }

    #[test]
    fn a_rule_can_have_another_look_without_the_focus() {
        let mut bar = all_on();
        bar.maximized.rules = vec![BarRule { unfocused: Some(BarLook::of(BarStyle::Blur)), ..rule("app1", BarStyle::Opaque) }];
        let mut world = World { windows: vec![open(1, LEFT, true)], front: 1, ..Default::default() };
        assert_eq!(choose(&bar, &world, Some(LEFT), named).1.style, BarStyle::Opaque);
        world.front = 9;
        assert_eq!(choose(&bar, &world, Some(LEFT), named).1.style, BarStyle::Blur);
    }
}
