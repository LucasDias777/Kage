//! Textos do motor: o menu da bandeja, o menu do clique direito das skins e os avisos do Windows.

pub const TEXTS: &[crate::Row] = &[
    // bandeja
    ("Kage (pausado)", "Kage (paused)", "Kage (en pausa)"),
    ("Abrir o Kage", "Open Kage", "Abrir Kage"),
    ("Fechar todos os wallpapers", "Close all wallpapers", "Cerrar todos los wallpapers"),
    ("Pausar wallpapers", "Pause wallpapers", "Pausar wallpapers"),
    ("Próximo wallpaper", "Next wallpaper", "Siguiente wallpaper"),
    ("Alterar wallpaper", "Change wallpaper", "Cambiar wallpaper"),
    ("Customizar wallpaper", "Customize wallpaper", "Personalizar wallpaper"),
    ("Relatar um problema", "Report a problem", "Informar de un problema"),
    ("Sair", "Exit", "Salir"),
    // atualização
    ("O Kage está atualizado", "Kage is up to date", "Kage está actualizado"),
    ("Atualização disponível: versão {}", "Update available: version {}", "Actualización disponible: versión {}"),
    ("Não deu para procurar atualização", "Could not check for updates", "No se pudo buscar actualizaciones"),
    ("Procurar atualização", "Check for updates", "Buscar actualizaciones"),
    ("Procurando atualização...", "Checking for updates...", "Buscando actualizaciones..."),
    ("Kage {} disponível", "Kage {} available", "Kage {} disponible"),
    ("Clique para ver o que muda e atualizar.", "Click to see what changes and update.", "Haz clic para ver qué cambia y actualizar."),
    ("Você está na {}. Instalar leva alguns segundos e mantém wallpapers, skins e configurações.", "You are on {}. Installing takes a few seconds and keeps wallpapers, skins and settings.", "Estás en la {}. Instalar tarda unos segundos y mantiene wallpapers, skins y configuración."),
    // skins
    ("Abrir no Kage", "Open in Kage", "Abrir en Kage"),
    ("Recarregar skin", "Reload skin", "Recargar skin"),
    ("Desligar skin", "Turn off skin", "Apagar skin"),
];
