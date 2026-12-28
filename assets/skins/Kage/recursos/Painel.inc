; Painel de cantos cortados com o título em Kage Display e a linha em degrau, a mesma do Relógio.
; A skin define Largura, Altura e Titulo em [Variables].

[Fundo]
Meter=Shape
Shape=Chamfer 0.5,0.5,(#Largura#-1),(#Altura#-1),20 | Fill Color #Painel# | StrokeWidth 1 | Stroke Color #Borda#

[NomeDoPainel]
Meter=String
FontFace=Kage Display
FontColor=#Forte#
FontSize=11.5
InlineSetting=CharacterSpacing | 0 | 3.4
AntiAlias=1
StringCase=Upper
X=#Margem#
Y=17
Text=#Titulo#

[Degrau]
Meter=Shape
MeterStyle=Icone
Shape=Polyline #Margem#,45,([NomeDoPainel:XW]+2),45,([NomeDoPainel:XW]+18),29,(#Largura#-#Margem#),29 | Extend TracoFino
