"""Ícones das skins do Kage: converte desenhos do Lucide (licença ISC) para uma linha só por ícone, no
formato que o motor lê (`Shape=SvgPath x,y,escala; #IconeSol#`).

Uso: python tools/skins/gerar_icones.py <pasta icons do lucide-react> assets/skins/Kage/recursos/Icones.inc
"""
import re
import sys
from pathlib import Path

ICONES = {
    "Baixar": "arrow-down", "Subir": "arrow-up", "Lixeira": "trash-2", "Esvaziar": "eraser", "Abrir": "folder-open",
    "Busca": "search", "Tocar": "play", "Pausar": "pause", "Anterior": "skip-back", "Proxima": "skip-forward", "Zerar": "rotate-ccw",
    "Som": "volume-2", "Mudo": "volume-x", "Musica": "music", "Esquerda": "chevron-left", "Direita": "chevron-right",
    "Certo": "check", "Lapis": "pencil", "Raio": "zap", "Tomada": "plug", "Gota": "droplet", "Vento": "wind", "Termometro": "thermometer",
    "Pin": "map-pin", "Sol": "sun", "Lua": "moon", "SolNuvem": "cloud-sun", "LuaNuvem": "cloud-moon", "Nuvem": "cloud",
    "Nevoa": "cloud-fog", "Garoa": "cloud-drizzle", "Chuva": "cloud-rain", "Neve": "cloud-snow", "Trovoada": "cloud-lightning",
    "Downloads": "download", "Documentos": "file-text", "Imagens": "image", "Videos": "film", "Computador": "monitor",
    "Ajustes": "settings", "Cadeado": "lock", "Dormir": "moon-star", "Reiniciar": "refresh-cw", "Desligar": "power",
}


def numeros(texto):
    return {k: float(v) for k, v in re.findall(r'(\w+): "(-?[\d.]+)"', texto)}


def f(n):
    return f"{n:g}"


def circulo(cx, cy, rx, ry):
    return f"M{f(cx - rx)} {f(cy)}a{f(rx)} {f(ry)} 0 1 0 {f(2 * rx)} 0a{f(rx)} {f(ry)} 0 1 0 {f(-2 * rx)} 0z"


def absoluto(d):
    """Um `m` no começo de um desenho é o ponto absoluto; junto de outros desenhos ele andaria a partir do anterior."""
    m = re.match(r"m\s*(-?[\d.]+)[ ,]*(-?(?:\d+\.?\d*|\.\d+))(.*)", d, re.S)
    if not m:
        return d
    resto = m[3].strip()
    return f"M{m[1]} {m[2]}" + ("l" if re.match(r"[-\d.]", resto) else "") + resto


def converter(fonte):
    partes = []
    for tipo, attrs in re.findall(r'\[\s*"(\w+)",\s*\{(.*?)\}\s*\]', fonte.split("export")[0], re.S):
        n = numeros(attrs)
        if tipo == "path":
            partes.append(absoluto(re.search(r'\bd: "([^"]+)"', attrs)[1]))
        elif tipo == "circle":
            partes.append(circulo(n["cx"], n["cy"], n["r"], n["r"]))
        elif tipo == "ellipse":
            partes.append(circulo(n["cx"], n["cy"], n["rx"], n["ry"]))
        elif tipo == "line":
            partes.append(f"M{f(n['x1'])} {f(n['y1'])}L{f(n['x2'])} {f(n['y2'])}")
        elif tipo in ("polyline", "polygon"):
            partes.append("M" + re.search(r'points: "([^"]+)"', attrs)[1] + ("z" if tipo == "polygon" else ""))
        elif tipo == "rect":
            x, y, w, h, r = n.get("x", 0), n.get("y", 0), n["width"], n["height"], n.get("rx", n.get("ry", 0))
            a = lambda dx, dy: f"a{f(r)} {f(r)} 0 0 1 {f(dx)} {f(dy)}" if r else ""
            partes.append(f"M{f(x + r)} {f(y)}h{f(w - 2 * r)}{a(r, r)}v{f(h - 2 * r)}{a(-r, r)}h{f(2 * r - w)}{a(-r, -r)}v{f(2 * r - h)}{a(r, -r)}z")
        else:
            raise SystemExit(f"desenho {tipo} não previsto")
    if not partes:
        raise SystemExit("ícone sem desenho")
    return "".join(partes)


def ler(pasta, arquivo):
    """O Lucide troca nomes: o arquivo antigo só aponta para o novo."""
    fonte = (Path(pasta) / f"{arquivo}.mjs").read_text(encoding="utf-8")
    outro = re.match(r"export \{ default \} from '\./([\w-]+)\.mjs'", fonte)
    return ler(pasta, outro[1]) if outro else fonte


def main(origem, saida):
    linhas = ["; Desenhos dos icones, numa grade de 24 por 24. Lucide (lucide.dev), licenca ISC.",
              "; Gerado por tools/skins/gerar_icones.py: nao editar a mao.", "[Variables]"]
    for nome, arquivo in ICONES.items():
        linhas.append(f"Icone{nome}={converter(ler(origem, arquivo))}")
    Path(saida).write_text("\n".join(linhas) + "\n", encoding="utf-8", newline="\n")
    print(len(ICONES), "ícones em", saida)


if __name__ == "__main__":
    main(*sys.argv[1:3])
