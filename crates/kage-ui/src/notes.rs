//! Notas de cada versão, mostradas em "Novidades". Ficam dentro do .exe para abrir sem internet.
//! Ao lançar uma versão, acrescente a dela no topo e use o mesmo texto na release do GitHub. A tradução
//! vai em `kage-text/src/notes.rs`.

pub struct Note {
    pub version: &'static str,
    pub date: &'static str,
    pub title: &'static str,
    pub items: &'static [&'static str],
}

pub const NOTES: &[Note] = &[
    Note {
        version: "1.0.0",
        date: "31 de dezembro de 2026",
        title: "Tudo na pasta do Kage",
        items: &[
            "As skins agora ficam na pasta do próprio Kage, junto com os wallpapers. As que você já tinha vão para lá sozinhas, com as suas mudanças e no mesmo lugar da tela.",
            "Se você usa o Rainmeter, as skins dele continuam na pasta dele e seguem aparecendo na lista do Kage.",
            "Dicas nos botões: pare o mouse em cima de um ícone para ver o que ele faz.",
            "Kage e Kage RGB com o mesmo número: os dois chegam juntos à versão 1.0.0 e, daqui para frente, andam iguais.",
        ],
    },
    Note {
        version: "0.9.0",
        date: "30 de dezembro de 2026",
        title: "Atualização numa tela só dela",
        items: &[
            "Tela nova de atualização: o seu wallpaper aparece aos poucos enquanto a versão nova baixa, com cada passo à vista. Dá para fechar a tela no meio, que a instalação continua.",
            "Depois de atualizar, a mesma tela conta o que mudou.",
            "Carrossel com exemplos: a ordem em sequência e a aleatória aparecem funcionando lado a lado, com os seus wallpapers. Clicar em uma delas escolhe.",
            "Novidades em duas colunas: escolha a versão à esquerda e leia o que mudou à direita.",
            "A notificação do Windows de versão nova ganhou uma imagem.",
            "Com um diálogo aberto, a página de trás não rola mais com a rodinha do mouse.",
            "Se o arquivo da versão nova vier estragado, o Kage avisa e continua na de antes, sem a caixa de erro do Windows.",
        ],
    },
    Note {
        version: "0.8.1",
        date: "29 de dezembro de 2026",
        title: "Ícone novo, sem fundo",
        items: &[
            "Ícone novo na bandeja, no menu Iniciar, na barra de tarefas e no Gerenciador de Tarefas: só o símbolo do Kage, sem o quadrado preto, com um contorno fino que aparece no claro e no escuro.",
            "Com a janela aberta, o ícone do Kage na barra de tarefas sai nítido, sem serrilhado.",
        ],
    },
    Note {
        version: "0.8.0",
        date: "29 de dezembro de 2026",
        title: "Páginas da web, protetor de tela e barra de tarefas",
        items: &[
            "Páginas da web e vídeos do YouTube como wallpaper: cole o endereço em Adicionar. Entram na biblioteca com foto e nome, e funcionam com vários monitores, carrossel, volume e brilho. Param quando um jogo cobre a tela.",
            "Aba Barra de tarefas: transparente, desfocada, acrílica ou de uma cor, com uma aparência para cada situação, como janela aberta, menu Iniciar e pesquisa. Aceita regras por programa e uma configuração por monitor.",
            "Protetor de tela: depois do tempo que você escolher sem mexer no computador, o wallpaper cobre todos os monitores. Dá para a tela escurecer aos poucos antes e para o Windows pedir a senha na volta.",
            "Som dos wallpapers: um volume para todos, em Configurações › Geral. Começa mudo.",
            "Imagem da Área de Trabalho: um quadro do wallpaper vira o papel de parede do Windows, que é o que aparece com o Kage fechado. Desligar devolve o que você tinha.",
            "Em Desempenho, dá para o vídeo voltar ao começo quando você desbloqueia o computador.",
            "Logo nova e cores novas: o modo escuro é um cinza em que os wallpapers escuros não somem no fundo, e o destaque agora é laranja.",
            "Biblioteca e skins em páginas de 30, e telas que abrem na hora mesmo com mil wallpapers.",
        ],
    },
    Note {
        version: "0.7.0",
        date: "28 de dezembro de 2026",
        title: "30 skins do Kage e três idiomas",
        items: &[
            "29 skins novas, desenhadas para o Kage, que com o Relógio somam 30: hora e data, computador, música e som, e dia a dia. Tem clima, calendário, fusos, contagem, bateria, o que está tocando, notas, tarefas, atalhos e muito mais, separadas por assunto na aba Skins.",
            "Cada skin tem o tamanho, de 50% a 250%, e as próprias opções em Configurar a skin: a cidade do clima, as cidades dos fusos, a data da contagem, os minutos do foco.",
            "Português, inglês e espanhol, em Configurações › Geral. A troca vale na hora para a janela, a bandeja, os avisos e as skins do Kage.",
            "Agora ficam ligadas até 5 skins ao mesmo tempo, em vez de 3.",
            "Janela bem mais leve com muita coisa dentro: com mil wallpapers, ela abre em menos de 1 segundo, a rolagem não trava mais e a memória cai para menos de um terço.",
            "A barra da esquerda recolhe e deixa só os ícones: clique na seta redonda ou use Ctrl+B. Arraste a borda para escolher a largura.",
            "Os cards acompanham o tamanho da janela e fecham a fileira, sem sobra do lado.",
            "No pé do menu, quantas skins estão ligadas e quanto de memória e de processador o motor do Kage está usando.",
            "Carrossel com mais de um monitor: telas com o mesmo wallpaper trocam juntas, e telas com wallpapers diferentes continuam diferentes.",
        ],
    },
    Note {
        version: "0.6.2",
        date: "24 de dezembro de 2026",
        title: "Abas mais claras",
        items: &[
            "Em Minha biblioteca e em Skins, a barrinha que marca a aba aberta agora fica embaixo do ícone e do nome, e não só do nome.",
        ],
    },
    Note {
        version: "0.6.1",
        date: "24 de dezembro de 2026",
        title: "Atualizou, voltou para a tela",
        items: &[
            "O Kage volta sozinho depois de atualizar: a janela fecha, reabre na versão nova, no mesmo lugar, e um cartão conta que deu certo. Antes ela podia fechar e não voltar.",
            "Aviso de versão nova num cartão: mostra o que muda e instala ali mesmo, com o andamento na tela. O botão Depois deixa o aviso para daqui a 3 dias.",
            "Aviso também com a janela fechada: a notificação do Windows traz os botões Instalar agora e Depois.",
            "Atualização mais segura: antes de fechar, o Kage confere se a versão nova abre no seu PC. Se não abrir, a de antes volta para o lugar.",
        ],
    },
    Note {
        version: "0.6.0",
        date: "24 de dezembro de 2026",
        title: "Carrossel, arrastar para adicionar e telas novas",
        items: &[
            "Carrossel: os wallpapers trocam sozinhos no tempo que você escolher, de 1 minuto a 1 dia, em sequência ou em ordem aleatória. Passa por toda a biblioteca ou só pelos que você marcar, com vídeo, imagem e GIF. Com um jogo ou uma janela cobrindo a tela, a troca espera. Fica no botão Carrossel, na biblioteca.",
            "Trocar de wallpaper não pisca mais: um some enquanto o outro aparece, sem mostrar o papel de parede do Windows no meio.",
            "Arraste vídeos, imagens, GIFs ou uma pasta para a janela do Kage e eles entram na biblioteca. Dá para acompanhar cada arquivo, acertar o nome e já usar na tela.",
            "Skins do Rainmeter também entram arrastando: o pacote .rmskin, um .zip ou a pasta. O Kage mostra as skins que vêm dentro, avisa as que não funcionam por completo e instala só as que você marcar.",
            "Escolher o monitor ficou mais claro: cada tela mostra a resolução e como o wallpaper vai ficar antes de você confirmar. A tela Monitores mostra o que está em cada um e deixa trocar, customizar ou tirar.",
            "O arquivo adicionado agora fica guardado na pasta do Kage. Remover da biblioteca devolve à pasta de origem, e Mover para a Lixeira manda para a Lixeira do Windows. O que já estava na biblioteca continua onde está.",
            "Pesquisa também nas skins e em cada aba de Configurações, sem ligar para acentos. A visualização da skin, no menu do card, mostra ela funcionando antes de ligar.",
            "A janela lembra o tamanho e a posição. Em Configurações › Geral dá para abrir sempre no meio da tela ou voltar ao tamanho padrão.",
            "Uma biblioteca com mil wallpapers abre na hora e gasta a mesma memória de uma pequena.",
            "Ao voltar de uma pausa, a imagem não pula mais: o vídeo continua do ponto certo, no encaixe certo.",
        ],
    },
    Note {
        version: "0.5.0",
        date: "20 de dezembro de 2026",
        title: "Volta sozinho quando o Explorer reinicia",
        items: &[
            "Quando o Explorer do Windows reinicia, o wallpaper não some mais: o Kage percebe e volta para trás dos ícones em poucos segundos, sem fechar e abrir nada. Isso acontece, por exemplo, quando um instalador precisa trocar arquivos que o Explorer está usando, quando o Explorer trava ou quando ele é reiniciado pelo Gerenciador de Tarefas.",
            "As skins da camada No desktop também voltam para logo acima dos ícones depois do reinício.",
        ],
    },
    Note {
        version: "0.4.0",
        date: "25 de novembro de 2026",
        title: "Volta sozinho depois de trocar o driver de vídeo",
        items: &[
            "Atualizar ou reinstalar o driver da placa de vídeo não deixa mais a área de trabalho sem wallpaper: o Kage percebe que a placa reiniciou e volta com o wallpaper e as skins em poucos segundos, sem fechar e abrir nada.",
            "O wallpaper de cada monitor fica guardado pelo modelo da tela, e não mais pelo número que o Windows dá ao monitor, que muda quando o driver é trocado. Quem já usa o Kage não precisa escolher de novo: a configuração é convertida sozinha.",
            "Um erro que se repete nas skins entra uma vez só no registro do motor, em vez de encher o arquivo sem parar.",
        ],
    },
    Note {
        version: "0.3.1",
        date: "22 de novembro de 2026",
        title: "Skin nova no mesmo lugar",
        items: &[
            "A skin ligada pela aba Skins aparece na mesma altura do Relógio que já vem ligado: centralizada, a 35% da altura da tela.",
        ],
    },
    Note {
        version: "0.3.0",
        date: "22 de novembro de 2026",
        title: "Relógio do Kage",
        items: &[
            "O Kage agora traz uma skin própria, o Relógio: o dia da semana em letras largas, a data e o horário com um enfeite em volta.",
            "O dia da semana usa a Kage Display, uma fonte desenhada para o Kage. O horário e a data usam a Quicksand.",
            "Numa instalação nova, o Relógio já aparece no centro da tela principal. Quem já usa o Kage encontra o Relógio na aba Skins, pronto para ligar.",
            "Para mudar o tamanho, use Editar skin no clique direito do Relógio e troque a Escala e o EspacoDia (1.30 e 12.26 numa tela de 2560x1440, 1.06 e 10 numa de 1920x1080).",
        ],
    },
    Note {
        version: "0.2.0",
        date: "14 de novembro de 2026",
        title: "Ícone na bandeja",
        items: &[
            "Ícone do Kage na bandeja do sistema: dois cliques abrem a janela, e o clique direito traz Abrir o Kage, Fechar todos os wallpapers, Pausar wallpapers, Alterar wallpaper, Customizar wallpaper, a atualização, Relatar um problema e Sair.",
            "Pausado pela bandeja, o ícone fica cinza e o wallpaper só volta quando você tira a marca; as skins continuam.",
            "Alterar wallpaper sorteia outro da sua biblioteca, em cada tela ou em todas, conforme a disposição.",
            "O motor procura versão nova sozinho, mesmo com a janela fechada, e avisa com um balão na bandeja.",
            "A opção Ícone da bandeja do sistema, em Configurações › Geral, agora funciona.",
            "Abrir o Kage de novo, pelo Menu Iniciar ou pela bandeja, traz a janela que já está aberta em vez de abrir outra.",
        ],
    },
    Note {
        version: "0.1.0",
        date: "14 de novembro de 2026",
        title: "Primeira versão",
        items: &[
            "Wallpaper animado com vídeo, imagem e GIF: um em cada monitor, o mesmo em todos ou um só atravessando as telas.",
            "Um decodificador por arquivo, na placa de vídeo: um vídeo 4K nos dois monitores gasta perto de 200 MB de RAM e quase nada de CPU.",
            "Pausa sozinho com jogo em tela cheia, janela maximizada, bateria e área de trabalho remota, e devolve a memória de vídeo quando fica parado.",
            "Skins na área de trabalho, cada uma na sua janela: arrastar, travar, transparência, camadas, clicar através e escolha de monitor.",
            "A skin do player mostra a música que está tocando no Windows, com botões e barra de tempo que funcionam.",
            "Tema claro e escuro, iniciar com o Windows e atualização pelo próprio aplicativo.",
        ],
    },
];

#[cfg(test)]
mod tests {
    #[test]
    fn every_note_is_translated() {
        for n in super::NOTES {
            for text in [n.date, n.title].iter().chain(n.items) {
                assert!(kage_core::has_translation(text), "{} sem tradução: {text}", n.version);
            }
        }
    }
}
