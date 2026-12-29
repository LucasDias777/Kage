# Faz todas as imagens da marca a partir das duas artes 4K de assets/brand. Pede o Pillow. uso: python tools/logo.py
#   kage-logo-escuro-4k.webp e kage-logo-claro-4k.webp: as artes, para o tema escuro e para o claro (fundo transparente)
# Tudo em WebP sem perda (igual ao PNG, com metade do peso ou menos), menos o que o Windows só aceita em PNG ou ICO.
# A logo que a janela embute já sai menor: aberta inteira, a arte 4K gastaria 19 MB de memória.
from pathlib import Path

from PIL import Image, ImageDraw

RAIZ = Path(__file__).resolve().parent.parent
MARCA, DOCS = RAIZ / "assets" / "brand", RAIZ / "docs" / "imagens"
PRETO = (16, 15, 14, 255)  # o preto da arte clara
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


def icone(figura, lado):
    """O símbolo sobre o preto da marca: solto, metade dele some num fundo claro ou num escuro."""
    ocupa = 0.86 if lado <= 24 else 0.80 if lado <= 48 else 0.74
    grande = lado * 8
    fundo = Image.new("RGBA", (grande, grande))
    ImageDraw.Draw(fundo).rounded_rectangle((0, 0, grande - 1, grande - 1), grande * 0.22, fill=PRETO)
    menor = figura.resize((round(grande * ocupa), round(grande * ocupa * figura.height / figura.width)), Image.LANCZOS)
    fundo.alpha_composite(menor, ((grande - menor.width) // 2, (grande - menor.height) // 2))
    return fundo.resize((lado, lado), Image.LANCZOS)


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
