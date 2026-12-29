<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/imagens/logo-escuro.webp" />
  <img src="docs/imagens/logo-claro.webp" alt="Kage" width="260" />
</picture>

<p>
  <strong>Wallpaper animado, skins e barra de tarefas com a sua cara no Windows, gastando quase nada.</strong>
</p>

<p>
  App nativo para Windows, com motor em Rust, que toca vídeo, imagem e GIF atrás dos ícones da área de trabalho e desenha skins (relógio, sistema, player de música) cada uma na sua janela. Um decodificador por arquivo, na placa de vídeo; pausa sozinho quando você está em jogo ou numa janela maximizada; devolve a memória de vídeo quando fica parado.
</p>

<br/>

<p>
  <img alt="Windows 10 e 11" src="https://img.shields.io/badge/Windows-10_|_11-0078D4?style=for-the-badge" />
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-CE422B?style=for-the-badge&logo=rust&logoColor=white" />
  <img alt="Versão 0.8.1" src="https://img.shields.io/badge/Vers%C3%A3o-0.8.1-00c46a?style=for-the-badge" />
  <img alt="Feito com Slint" src="https://img.shields.io/badge/Feito_com-Slint-2379F4?style=for-the-badge" />
</p>

<br/>

<a href="https://github.com/LucasDias777/Kage/releases/latest/download/Kage.zip"><img alt="Baixar o Kage" src="https://img.shields.io/badge/BAIXAR_O_KAGE-0078D4?style=for-the-badge&logo=windows&logoColor=white" width="210" /></a>

<br/><br/>

<img src="docs/imagens/biblioteca-escuro.webp" alt="Biblioteca de wallpapers no tema escuro" width="820" />

<br/>

<table>
  <tr>
    <td align="center"><img src="docs/imagens/skins.webp" alt="Skins instaladas" width="400" /></td>
    <td align="center"><img src="docs/imagens/biblioteca-claro.webp" alt="Biblioteca no tema claro" width="400" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Skins, cada uma com a prévia desenhada pelo próprio motor</sub></td>
    <td align="center"><sub>Tema claro, que segue o Windows ou fica fixo</sub></td>
  </tr>
</table>

</div>

---

## Sumário

- [O que o Kage faz](#o-que-o-kage-faz)
- [Skins](#skins)
- [Barra de tarefas](#barra-de-tarefas)
- [Leveza](#leveza)
- [Como funciona](#como-funciona)
- [Tecnologias](#tecnologias)
- [Estrutura do projeto](#estrutura-do-projeto)
- [Instalação](#instalação)
- [Atualização](#atualização)
- [Desinstalação](#desinstalação)
- [Compilar a partir do código](#compilar-a-partir-do-código)
- [Licença](#licença)
- [Créditos](#créditos)

## O que o Kage faz

| Recurso | Como funciona |
|---|---|
| **Vídeo, imagem e GIF** | MP4, MKV, WebM, MOV, PNG, JPG, WebP, BMP e GIF atrás dos ícones da área de trabalho. Arraste para a janela, escolha arquivos ou uma pasta inteira |
| **Biblioteca que guarda e devolve** | O arquivo adicionado sai da pasta onde estava e vai para a do Kage. **Remover da biblioteca** devolve o arquivo à pasta de origem; **Mover para a Lixeira** manda para a Lixeira do Windows |
| **Vários monitores** | Um wallpaper diferente em cada tela, o mesmo em todas ou um só atravessando as telas, escolhido num mapa com a proporção e a resolução de cada monitor e a prévia de como vai ficar |
| **Carrossel** | Os wallpapers trocam sozinhos no tempo que você escolher, de 1 minuto a 1 dia, em sequência ou em ordem aleatória, com vídeo, imagem e GIF. Passa por toda a biblioteca ou só pelos que você marcar. Um some enquanto o outro aparece, e com jogo ou janela cobrindo a tela a troca espera |
| **Ajuste por wallpaper** | Velocidade, brilho, contraste e saturação, e o encaixe na tela: preencher, ajustar ou esticar |
| **Pausa inteligente** | Para quando um jogo ou app está em tela cheia, quando outra janela está em foco (se você quiser), na bateria, na economia de bateria e na área de trabalho remota. Regras por app, por tela ou em todas as telas |
| **Memória devolvida** | Pausado por alguns minutos, o motor solta o decodificador e a memória de vídeo, e volta do ponto onde parou. Se preferir, ao desbloquear o computador o vídeo volta para o começo |
| **Som dos wallpapers** | Um volume para todos, em Configurações › Geral. Começa mudo, e com um vídeo em cada monitor só o do principal tem som |
| **Protetor de tela** | Depois do tempo que você escolher sem mexer no computador, o wallpaper cobre todos os monitores, com a tela escurecendo aos poucos. Qualquer tecla, clique ou movimento do mouse tira, e dá para o Windows pedir a senha na volta. Não entra com vídeo, jogo ou apresentação na tela |
| **Páginas da web e YouTube** | Cole o endereço de uma página ou de um vídeo do YouTube em **Adicionar** e ele vira wallpaper, com foto, nome, volume, brilho e carrossel como os outros. Um navegador só para todas as telas, que existe apenas com uma página em uso, para quando um jogo cobre a tela e não deixa a página abrir janela, baixar arquivo nem usar câmera ou microfone. Precisa de internet e do WebView2, que já vem no Windows 11 e na maioria dos Windows 10. É só para ver: cliques não vão para a página |
| **Imagem da área de trabalho** | Um quadro do wallpaper vira o papel de parede do Windows, que é o que aparece com o Kage fechado. Desligar a opção devolve o que você tinha |
| **Skins do Rainmeter** | Arraste o pacote `.rmskin`, um `.zip` ou a pasta: o Kage mostra as skins que vêm dentro, avisa as que não funcionam por completo e instala só as que você marcar |
| **Skins na área de trabalho** | Relógio, data, CPU, memória, disco, rede, player de música e mais, cada skin numa janela própria: arrastar, travar, transparência, camadas (sempre visível, normal, no desktop), clicar através, sumir ao passar o mouse e escolha de monitor. **Visualização da skin**, no menu do card, mostra ela funcionando antes de ligar |
| **30 skins do Kage** | Já vêm com ele, desenhadas para ele: relógios, calendário, fusos, contagem, cronômetro, foco, sistema, processador, placa de vídeo, memória, discos, rede, latência, bateria, Lixeira, música, ondas do som, volume, clima, Lua, notas, tarefas, atalhos, busca e energia. Cada uma tem tamanho, posição e as próprias opções na janela |
| **Barra de tarefas** | Transparente, desfocada, acrílica ou de uma cor, com uma aparência para cada situação: área de trabalho, janela aberta, janela maximizada, menu Iniciar, pesquisa, Visão de tarefas e economia de bateria. Aceita regras por programa |
| **Três idiomas** | Português, inglês e espanhol, em Configurações › Geral. A troca vale na hora para a janela, a bandeja, os avisos e as skins do Kage |
| **Tocando agora** | A skin do player mostra a música que está tocando no Windows (Spotify, navegador, qualquer app com os controles de mídia do sistema), com tocar, pausar, avançar, voltar e barra de tempo clicável |
| **Janela leve** | Biblioteca, skins e configurações numa janela própria, com barra de título do Kage, tema claro e escuro e fundo personalizado. Fechada, não gasta nada: quem fica rodando é só o motor |
| **Ícone na bandeja** | Dois cliques abrem a janela. O clique direito traz Abrir o Kage, Fechar todos os wallpapers, Pausar wallpapers (o ícone fica cinza), Alterar wallpaper (sorteia outro da biblioteca; com o carrossel ligado, passa para o próximo), Customizar wallpaper, Barra de tarefas (liga, desliga e troca o estilo e a cor de cada situação), o estado da atualização, Relatar um problema e Sair. Dá para esconder o ícone em Configurações › Geral |
| **Inicia com o Windows** | Uma chave em Configurações › Geral; o motor abre sozinho com o seu usuário, sem permissão de administrador |
| **Atualização pelo app** | Procura versão nova nas Releases deste repositório e avisa num cartão na janela ou, com ela fechada, pela notificação do Windows. **Instalar agora** baixa, confere, troca os arquivos e o Kage volta sozinho na versão nova |
| **Novidades** | Depois de cada atualização, um cartão conta que deu certo e leva à tela com o que entrou na versão |

<table>
  <tr>
    <td align="center"><img src="docs/imagens/monitores.webp" alt="Mapa dos monitores" width="400" /></td>
    <td align="center"><img src="docs/imagens/skin-configuracoes.webp" alt="Opções de uma skin" width="400" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Escolha do monitor e da disposição</sub></td>
    <td align="center"><sub>Opções de uma skin, separadas por tela</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/imagens/desempenho.webp" alt="Regras de desempenho" width="400" /></td>
    <td align="center"><img src="docs/imagens/novidades.webp" alt="Tela de novidades" width="400" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Regras de pausa e liberação de memória</sub></td>
    <td align="center"><sub>Novidades da versão instalada</sub></td>
  </tr>
</table>

<div align="center">
  <img src="docs/imagens/bandeja.png" alt="Menu do ícone na bandeja" width="230" />
  <br/>
  <sub>Menu do ícone na bandeja</sub>
</div>

## Skins

O Kage lê skins no formato `.ini` usado pelo Rainmeter e desenha tudo sozinho, com Direct2D e DirectWrite: não precisa de outro programa instalado. Para adicionar, arraste o pacote (`.rmskin`, `.zip` ou a pasta) para a janela do Kage, ou use o **+** na aba **Skins**. Cada pacote fica numa pasta dentro de `Documentos\Rainmeter\Skins` (ou na pasta configurada no `Rainmeter.ini`, se existir). Se um arquivo de lá for diferente do que está chegando, o antigo vai para `@Backup` antes.

| Já funciona | Ainda não |
|---|---|
| Variáveis, `@include`, fórmulas, `MeterStyle`, variáveis de seção (`[Medida]`, `[Medida:%]`) | Scripts Lua (`Measure=Script`) |
| Medidas de tempo, cálculo, texto (`String`), CPU, memória, disco e rede, com `Substitute` e `RegExpSubstitute` | `WebParser` |
| Medidores de texto, imagem, forma, barra, linha e histograma, e a imagem de fundo da skin | Plugins em DLL de terceiros |
| O que alguns plugins fazem, pelo próprio Kage: `InputText`, `RecycleManager`, `PowerPlugin`, `Win7AudioPlugin`, `PingPlugin` e parte do `SysInfo` | |
| Plugins de "tocando agora" (`NowPlaying` e `WebNowPlaying`), lidos dos controles de mídia do Windows | Os plugins, layouts e programas que vêm dentro de um pacote `.rmskin`: só as skins são instaladas |
| Cliques, duplo clique, rodinha e as ações `SetVariable`, `SetOption`, `Show/Hide/ToggleMeter`, `CommandMeasure`, `WriteKeyValue` (o valor fica na configuração do Kage), `Toggle/Activate/DeactivateConfig`, `Refresh` e abrir programas | |

Para proteger o desempenho, ficam ligadas **até 5 skins ao mesmo tempo**, somando todas as telas. Os arquivos das skins nunca são reescritos pelo Kage: posição, transparência e as outras opções ficam na configuração do próprio Kage.

### As skins do Kage

São 30, todas desenhadas para o Kage, com os mesmos cantos cortados e a mesma linha em degrau. O Kage instala as skins em `Kage`, dentro da pasta de skins, e na aba **Skins** elas ficam separadas por assunto:

| Assunto | Skins |
|---|---|
| **Hora e data** | Relógio, Relógio de Ponteiros, Relógio Alto, Calendário, Fusos, Contagem, Cronômetro, Foco, Progresso, Saudação |
| **Computador** | Sistema, Processador, Placa de Vídeo, Memória, Programas, Discos, Rede, Latência, Bateria, Lixeira |
| **Música e som** | Tocando Agora, Ondas, Volume |
| **Dia a dia** | Clima, Lua, Notas, Tarefas, Atalhos, Busca, Energia |

- **Opções na janela:** em **Configurar a skin** ficam o tamanho (50% a 250%) e o que cada uma deixa escolher: a cidade do clima, as cidades dos fusos, a data da contagem, os minutos do foco.
- **Mudar as cores de todas:** edite `Kage\@Resources\Estilo.inc`. Uma versão nova do Kage só troca os arquivos que você não mexeu, e uma skin apagada da pasta não volta.
- **Clima:** os dados são do [Open-Meteo](https://open-meteo.com). Só o nome da cidade que você escreve sai do computador; sem cidade, nada é pedido à internet.
- **Ondas:** ouve o que sai para o alto-falante, nunca o microfone, e não grava nada.
- **Energia:** o primeiro clique só arma o botão; é preciso um segundo para reiniciar ou desligar.

Os títulos e os números usam a **Kage Display**, uma fonte desenhada para o Kage e gerada por `tools/fonte/gerar_fonte.py`. Os textos usam a **Quicksand**.

## Barra de tarefas

A aba **Barra de tarefas** muda a aparência da barra do Windows. Nasce desligada: enquanto a chave do alto da aba não for ligada, a barra é a do Windows e nada roda.

| Estilo | Como fica |
|---|---|
| **Normal** | Como o Windows desenha |
| **Opaco** | Uma cor lisa |
| **Transparente** | O wallpaper aparece nítido atrás da barra, com a cor por cima na opacidade que você escolher |
| **Desfoque** | O que está atrás aparece desfocado |
| **Acrílico** | Desfoque com textura, como nos menus do Windows |

- **Uma aparência por situação.** Cada situação tem estilo, cor e opacidade. No Windows 10, também o botão Mostrar área de trabalho, à vista ou escondido; no Windows 11, a linha fina de cima e a força do desfoque. Quando mais de uma vale, a ordem é: economia de bateria, Visão de tarefas, menu Iniciar, pesquisa, janela maximizada, janela aberta e, por fim, a área de trabalho. Situação desligada passa a vez para a seguinte.
- **Um ou vários monitores.** Com **Sincronizar os monitores** ligado, as barras ficam sempre iguais e mudam juntas: abrir o Iniciar ou maximizar uma janela num monitor muda todas. Desligado, cada monitor tem a própria aparência, em cada situação, e segue só as janelas dele; **Usar em todos** leva a de um para os outros, e ligar a sincronia vale com a do monitor que está na tela.
- **Regras por programa.** Em janela aberta e maximizada, um programa pode ter a própria aparência, reconhecido pelo arquivo, pelo título ou pela classe da janela. Na maximizada, dá para escolher outra para quando ele não está em foco. Em **Janelas ignoradas** ficam as que não devem contar.
- **Cor na hora.** O seletor tem quadro, cores prontas, tons, a cor de destaque do Windows, RGB, HSV e código (`#RRGGBB`, ou `#RRGGBBAA` com a opacidade). A barra acompanha enquanto você escolhe; **Cancelar** volta ao que estava.
- **Pela bandeja também.** O menu do ícone do Kage tem uma lista para cada situação, com os estilos, a cor e o resto, e a sincronia dos monitores.
- **Junto com o Windows.** Com **Iniciar com o Windows** ligado (em Configurações, ou em **Avançado** nesta aba), a barra já entra com a sua aparência.
- **Ctrl+Alt+Shift+F1** refaz a barra do zero, se algum programa a deixar estranha.
- **À parte e de fora.** É um processo próprio (`kage-engine.exe --taskbar`), que o motor abre e fecha. No Windows 10, tudo é feito de fora do Explorer. No Windows 11 a barra só muda por dentro: uma peça do Kage (uma DLL assinada, gravada em `%APPDATA%\Kage\windows-11`) entra no Explorer quando você liga a barra. Desligado, encerrado ou se algo der errado, a barra volta ao normal do Windows. Se o Explorer cair duas vezes seguidas, o Kage para de mexer nela e avisa na aba.
- **Só um por vez.** Outro programa que também muda a barra disputa com o Kage; a aba avisa e oferece fechar o outro.
- **Windows 11 em teste.** A barra dele é outra e muda a cada versão: algum estilo pode não aparecer. O desfoque e o acrílico pedem os **Efeitos de transparência** ligados no Windows.

## Leveza

Medido num PC com dois monitores (2560x1440 e 1920x1080), com um vídeo 4K H.264 em Duplicar:

| Situação | Consumo |
|---|---|
| **Vídeo 4K nos dois monitores** | ~200 MB de RAM só com o vídeo (~250 MB com 3 skins ligadas), ~250 MB de memória de vídeo e menos de 1% de CPU: um decodificador só, na GPU, para todas as telas |
| **Pausado e liberado** | Memória de vídeo de 162 MB para 8 MB |
| **Imagem parada** | 0 ms de CPU depois de desenhada |
| **Janela aberta** | Cerca de 30 MB de RAM, com renderização por software (sem carregar o driver de vídeo) |
| **Janela fechada** | Nada: a janela é um processo separado e só o motor continua rodando |
| **Tamanho** | Motor com ~4 MB e janela com ~21 MB |
| **YouTube em 1440p, mudo** | ~250 MB de RAM, ~230 MB de memória de vídeo e cerca de 1,5% de CPU, enquanto toca. Pausado, 0% |

## Como funciona

```mermaid
flowchart LR
    subgraph PC["Seu computador"]
        Janela["kage.exe<br/>biblioteca, skins e configurações"]
        Config["%APPDATA%/Kage<br/>config.json, miniaturas e log"]
        Motor["kage-engine.exe<br/>motor em segundo plano"]
        Desktop["Área de trabalho<br/>wallpaper atrás dos ícones"]
        Skins["Janelas das skins<br/>Direct2D e DirectWrite"]
        Barra["Barra de tarefas<br/>processo à parte"]
        Midia["Controles de mídia do Windows<br/>o que está tocando"]
    end
    GitHub["Releases deste repositório<br/>versões novas"]

    Janela -->|grava e avisa| Config
    Config --> Motor
    Motor -->|Media Foundation na GPU| Desktop
    Motor --> Skins
    Motor -->|abre e fecha| Barra
    Midia --> Motor
    Motor -->|posição arrastada| Config
    Janela -->|procura e baixa| GitHub
```

- **A janela só edita a configuração.** Cada mudança vai para `%APPDATA%\Kage\config.json` e a janela avisa o motor, que aplica na hora. O que você faz direto na skin (arrastar, menu do clique direito) o motor grava de volta, e a janela relê.
- **O motor toca o wallpaper** pelo Media Engine do Media Foundation, em modo de servidor de quadros: o mesmo arquivo em várias telas abre uma fonte só. A janela fica presa atrás dos ícones da área de trabalho, como o papel de parede do Windows.
- **A pausa é por eventos do Windows**, não por varredura constante: o motor só confere a janela em foco quando ela muda.
- **A barra de tarefas** é cuidada por outro processo do motor, que acorda pelos mesmos eventos e só pinta as barras que mudaram.
- **As skins** são lidas pelo crate `kage-skins` e desenhadas pelo motor em janelas em camadas, com a transparência por pixel do próprio Windows.

## Tecnologias

| Parte | Tecnologia |
|---|---|
| Linguagem | Rust (edição 2024) |
| Janela | [Slint](https://slint.dev) 1.18, com renderização por software |
| Vídeo | Media Foundation (Media Engine) e Direct3D 11 |
| Imagem, GIF e skins | WIC, Direct2D e DirectWrite |
| Páginas da web | [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), num processo à parte, e o player oficial do YouTube |
| Sistema | [windows-rs](https://github.com/microsoft/windows-rs): Win32 e WinRT (controles de mídia, HTTP da atualização) |
| Ícones | [Lucide](https://lucide.dev) |

## Estrutura do projeto

```text
Kage/
├── crates/
│   ├── kage-core/      configuração compartilhada (config.json) entre janela e motor
│   ├── kage-engine/    motor: vídeo, imagem, GIF, pausa, skins e "tocando agora"
│   ├── kage-skins/     leitor de skins .ini: variáveis, fórmulas, medidas e medidores
│   ├── kage-taskbar/   aparência da barra de tarefas
│   ├── kage-taskbar-xaml/  a peça que pinta a barra do Windows 11, de dentro do Explorer
│   ├── kage-text/      textos em português, inglês e espanhol
│   ├── kage-web/       o navegador das páginas da web e do YouTube (WebView2), no processo à parte
│   └── kage-ui/        janela (Slint): biblioteca, skins, barra de tarefas, configurações e atualização
│       └── ui/         telas .slint e ícones
├── assets/
│   ├── brand/          logo e ícone do Kage
│   └── skins/Kage/     as skins do Kage, as fontes, os ícones e os textos delas (vão dentro do .exe)
├── tools/              geradores da fonte Kage Display e dos ícones das skins, e a assinatura dos arquivos
└── docs/imagens/       imagens deste README
```

## Instalação

O Kage roda no **Windows 10 ou 11**, só para o seu usuário, sem permissão de administrador.

1. Clique em **[Baixar o Kage](https://github.com/LucasDias777/Kage/releases/latest/download/Kage.zip)** e extraia o `Kage.zip` numa pasta só dele. Sugestão: `%LOCALAPPDATA%\Programs\Kage` (cole o caminho na barra do Explorador de Arquivos).
2. Abra o `kage.exe`. Se o Windows avisar que protegeu o computador, clique em **Mais informações** › **Executar assim mesmo**.
3. Clique em **+** para adicionar vídeos, imagens ou GIFs e clique num wallpaper para escolher a tela. O ícone do Kage aparece na bandeja do sistema (pode estar entre os ícones ocultos, na setinha ao lado do relógio).
4. Em **Configurações** › **Geral**, ligue **Iniciar com o Windows** para o wallpaper voltar sozinho depois de reiniciar.

O Kage é assinado por **Lucas Dias**: em **Propriedades** › **Assinaturas Digitais** dá para ver se o arquivo é o original. O certificado é do próprio autor, e não de uma autoridade paga, por isso o Windows de quem baixa ainda mostra o aviso do passo 2.

Os dois arquivos, `kage.exe` (a janela) e `kage-engine.exe` (o motor), ficam sempre na mesma pasta. As configurações, miniaturas e o log ficam em `%APPDATA%\Kage`, e os wallpapers da biblioteca, em `%APPDATA%\Kage\Biblioteca`.

## Atualização

O Kage procura versão nova nas [Releases](https://github.com/LucasDias777/Kage/releases) deste repositório, que é público: não precisa de login nem de conta no GitHub. O motor procura logo depois de ligar e a cada 12 horas; a janela, ao abrir. Com a janela à vista, o aviso é um cartão no canto dela, com o que muda; com ela fechada, é uma notificação do Windows. Os dois têm **Instalar agora** e **Depois**, que deixa o aviso para daqui a 3 dias. Também dá para procurar a qualquer hora em **Mais opções** (os três pontinhos) › **Atualizações**, ou pelo item de atualização do menu da bandeja.

<div align="center">
  <img src="docs/imagens/atualizacoes.webp" alt="Tela de atualizações" width="560" />
</div>

Quando há versão nova, aparece um pontinho azul nos três pontinhos e a tela de Atualizações mostra o que muda. Instalar baixa o `kage.exe` e o `kage-engine.exe` novos, confere o tamanho e o SHA-256 que o GitHub publica, troca os da pasta e confere se a versão nova abre no seu PC. Depois o motor reabre e a janela fecha e volta sozinha, no mesmo lugar, com um cartão que confirma a atualização. Wallpapers, skins e configurações ficam. Se algo falhar, o Kage diz o motivo e continua na versão de antes.

Baixar o `Kage.zip` de novo e extrair por cima (com o Kage fechado) também atualiza.

## Desinstalação

1. Em **Configurações** › **Geral**, desligue **Iniciar com o Windows**. Se ligou **Imagem da Área de Trabalho** em **Plano de Fundo**, desligue também, para o Windows voltar ao papel de parede que você tinha.
2. Clique com o botão direito no ícone do Kage na bandeja e em **Sair** (ou, em **Configurações** › **Sistema**, clique em **Parar**).
3. Apague a pasta onde você extraiu o Kage e, se quiser apagar também a biblioteca e as configurações, a pasta `%APPDATA%\Kage`. Os seus vídeos e imagens moram nela: antes de apagar, use **Remover da biblioteca** nos que quiser guardar, e eles voltam para a pasta de origem.
4. Se o Kage já mostrou uma notificação do Windows, ela deixou dois registros do seu usuário, que dão o nome e os botões dela. Para tirar, no PowerShell: `reg delete HKCU\Software\Classes\kage /f` e `reg delete HKCU\Software\Classes\AppUserModelId\LucasDias777.Kage /f`.

## Compilar a partir do código

Precisa do [Rust](https://rustup.rs) com o alvo MSVC e das Ferramentas de Build do Visual Studio com o SDK do Windows.

```powershell
git clone https://github.com/LucasDias777/Kage.git
cd Kage
cargo build --release
```

Os executáveis saem em `target\release`. A cópia compilada assim não se atualiza pelo GitHub (ela é atualizada pelo código). Para rodar os testes: `cargo test`.

Para publicar, com o certificado do autor na conta do Windows: `$env:KAGE_ASSINAR = 1; cargo build --release` (assina a peça do Windows 11 antes de ela ir para dentro do motor) e `tools\assinar.ps1 target\release\kage.exe target\release\kage-engine.exe`.

## Licença

O Kage é distribuído sob a **[PolyForm Noncommercial 1.0.0](LICENSE)**: você pode usar, estudar, modificar e compartilhar para fins pessoais e não comerciais. **Vender o Kage, cobrar por ele ou usá-lo em produto ou serviço comercial não é permitido.**

## Créditos

- **[Slint](https://slint.dev)**, a biblioteca da janela, usada sob a licença Royalty-free para aplicativos de desktop.
- **[Lucide](https://lucide.dev)**, os ícones da janela e das skins, sob a licença ISC (texto em `crates/kage-ui/ui/icons/LICENSE-lucide.txt`).
- **[Open-Meteo](https://open-meteo.com)**, os dados da skin Clima, sob a licença CC BY 4.0.
- **[windows-rs](https://github.com/microsoft/windows-rs)**, **[serde](https://serde.rs)**, **[regex](https://github.com/rust-lang/regex)** e **[rfd](https://github.com/PolyMeilex/rfd)**, sob as licenças MIT ou Apache 2.0.
- **Kage Display**, a fonte das skins, faz parte do Kage e segue a mesma licença.
- **[Quicksand](https://github.com/andrew-paglinawan/QuicksandFamily)**, de Andrew Paglinawan, a fonte dos textos das skins, sob a SIL Open Font License 1.1 (texto em `assets/skins/Kage/recursos/OFL-Quicksand.txt`).
