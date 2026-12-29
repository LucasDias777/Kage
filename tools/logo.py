# Faz todas as imagens da marca a partir das duas artes 4K de assets/brand. Pede o Pillow. uso: python tools/logo.py
#   kage-logo-escuro-4k.webp e kage-logo-claro-4k.webp: as artes, para o tema escuro e para o claro (fundo transparente)
# Tudo em WebP sem perda (igual ao PNG, com metade do peso ou menos), menos o que o Windows só aceita em PNG ou ICO.
# A logo que a janela embute já sai menor: aberta inteira, a arte 4K gastaria 19 MB de memória.
from pathlib import Path

from PIL import Image, ImageChops, ImageFilter

RAIZ = Path(__file__).resolve().parent.parent
MARCA, DOCS = RAIZ / "assets" / "brand", RAIZ / "docs" / "imagens"
PRETO = (16, 15, 14, 255)  # o preto da arte clara
CREME, LARANJA = (255, 248, 240, 255), (255, 80, 16, 255)
# Altura da logo embutida: a maior na tela tem 48 px, e com a tela em 300% são 144. Maior, só atrasaria a abertura.
ALTURA = 144
ALTURA_README = 240
ICONES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)


def arte(tema):
    imagem = Image.open(MARCA / f"kage-logo-{tema}-4k.webp").convert("RGBA")
    return imagem.crop(imagem.getchannel("A").getbbox())


def altura(imagem, h):
    return imagem.resize((round(imagem.width * h / imagem.height), h), Image.LANCZOS)


def simbolo(logo):
    """Até a primeira coluna vazia: o que vem depois é a palavra."""
    alfa = logo.getchannel("A")
    vazia = next(x for x in range(logo.width) if not alfa.crop((x, 0, x + 1, logo.height)).getbbox())
    parte = logo.crop((0, 0, vazia, logo.height))
    return parte.crop(parte.getchannel("A").getbbox())


def engorda(mascara, pontos):
    pontos = round(pontos)
    while pontos > 0:
        passo = min(pontos, 6)
        mascara = mascara.filter(ImageFilter.MaxFilter(2 * passo + 1))
        pontos -= passo
    return mascara


def placas(figura):
    """O recorte da placa da frente, laranja, e o da de trás, creme."""
    alfa, azul = figura.getchannel("A"), figura.getchannel("B")
    frente = ImageChops.multiply(azul.point(lambda v: 255 if v < 130 else 0), alfa)
    creme = azul.point(lambda v: 255 if v > 200 else 0)
    return frente, ImageChops.multiply(ImageChops.subtract(alfa, frente), creme)


def icone(figura, lado):
    """Só o símbolo, sem fundo, com um fio preto em volta: sem ele, a placa creme some onde o Windows é branco."""
    grande, fio = lado * 8, max(1.0, lado * 0.035)
    largura = round((lado - 2 * fio) * 8)
    altura = round(largura * figura.height / figura.width)
    # Nos pequenos, a borda de cima cai na grade da tela.
    lugar = (grande - largura) // 2, (grande - altura) // 2 if lado > 32 else round((grande - altura) / 16) * 8
    recortes = []
    for placa in placas(figura):
        recortes.append(Image.new("L", (grande, grande)))
        recortes[-1].paste(placa.resize((largura, altura), Image.LANCZOS), lugar)
    frente, tras = recortes
    if lado <= 32:
        # O vão entre as placas, que na arte teria menos de um ponto.
        tras = ImageChops.subtract(tras, engorda(frente, 8 if lado <= 24 else 10))
    contorno = engorda(ImageChops.lighter(frente, tras), fio * 8).filter(ImageFilter.GaussianBlur(1))
    pronto = Image.new("RGBA", (grande, grande))
    for recorte, cor in ((contorno, PRETO), (tras, CREME), (frente, LARANJA)):
        camada = Image.new("RGBA", (grande, grande), cor)
        camada.putalpha(recorte)
        pronto.alpha_composite(camada)
    return pronto.convert("RGBa").resize((lado, lado), Image.BOX).convert("RGBA")


for tema in ("escuro", "claro"):
    logo = arte(tema)
    for lugar, h in ((MARCA / f"kage-logo-{tema}.webp", ALTURA), (DOCS / f"logo-{tema}.webp", ALTURA_README)):
        altura(logo, h).save(lugar, lossless=True, quality=100, method=6)
figura = simbolo(arte("escuro"))
prontos = [icone(figura, lado) for lado in ICONES]
prontos[-1].save(MARCA / "kage-icon-256.png", optimize=True)
prontos[ICONES.index(96)].save(MARCA / "kage-notification.png", optimize=True)
# Capa das músicas que não têm uma (skin Tocando).
capa = Image.new("RGBA", (220, 220), PRETO)
menor = altura(figura, 112)
capa.alpha_composite(menor, ((220 - menor.width) // 2, (220 - menor.height) // 2))
capa.convert("RGB").save(RAIZ / "assets" / "skins" / "Kage" / "recursos" / "Capa.png", optimize=True)
prontos[-1].save(MARCA / "kage.ico", sizes=[(lado, lado) for lado in ICONES], append_images=prontos[:-1])
