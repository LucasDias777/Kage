; O visual comum das skins do Kage. Mude aqui e todas mudam juntas.
; Cores em vermelho,verde,azul,transparência (0 a 255).

[Variables]
@include=#@#Icones.inc
; Cor das letras e dos desenhos, sem a transparência.
Cor=255,255,255
Forte=#Cor#,255
Medio=#Cor#,178
Fraco=#Cor#,104
Trilho=#Cor#,36
; Painel atrás do texto. Painel=0,0,0,0 deixa a skin solta sobre o wallpaper.
Painel=10,12,16,168
Borda=#Cor#,34
; Título do painel (cada skin define o dela) e margem de dentro.
Titulo=
Margem=24

; ---------------------------------------------------------------- estilos

[Letra]
FontFace=Quicksand
FontColor=#Forte#
FontSize=12
AntiAlias=1

[LetraMedia]
FontFace=Quicksand
FontColor=#Medio#
FontSize=11
AntiAlias=1

[LetraFraca]
FontFace=Quicksand
FontColor=#Fraco#
FontSize=10
AntiAlias=1

[Numero]
FontFace=Kage Display
FontColor=#Forte#
FontSize=30
AntiAlias=1
InlineSetting=CharacterSpacing | 0 | 1.5

[Icone]
Traco=Fill Color 0,0,0,0 | StrokeWidth 1.9 | Stroke Color #Forte# | StrokeStartCap Round | StrokeEndCap Round | StrokeLineJoin Round
TracoMedio=Fill Color 0,0,0,0 | StrokeWidth 1.9 | Stroke Color #Medio# | StrokeStartCap Round | StrokeEndCap Round | StrokeLineJoin Round
TracoFino=Fill Color 0,0,0,0 | StrokeWidth 1.4 | Stroke Color #Fraco#
Cheio=Fill Color #Forte# | StrokeWidth 0
Vazio=Fill Color #Trilho# | StrokeWidth 0

; Área de clique sem desenho.
[Botao]
SolidColor=0,0,0,1
