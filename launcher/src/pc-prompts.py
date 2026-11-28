"""Drive the pinned iconicpink-blue tools with Makita's primary on-foot keys."""

import os
from pathlib import Path
import sys


BUTTONS = {
    4: "Up", 5: "Down", 6: "Left", 7: "Right",
    12: "LeftUp", 13: "LeftDown", 14: "LeftLeft", 15: "LeftRight", 16: "LS",
    25: "RS", 30: "A", 31: "B", 32: "X", 33: "Y", 34: "LB", 35: "LT",
    36: "RB", 37: "RT", 38: "Menu", 39: "View",
}
DIRECTIONS = {"UP": "up", "DOWN": "down", "LEFT": "left", "RIGHT": "right"}
MOUSE = {"MOUSE1": "left", "MOUSE2": "right", "MOUSE3": "wheel"}
KEY_LABELS = {
    "UP": "Up", "DOWN": "Dn", "LEFT": "Lt", "RIGHT": "Rt", "SPACE": "Spc",
    "ESCAPE": "Esc", "ESC": "Esc", "TAB": "Tab", "ENTER": "Enter",
    "BACKSPACE": "Bksp", "PAGEUP": "PgUp", "PAGEDOWN": "PgDn",
    "CAPSLOCK": "Caps", "LCTRL": "LCtrl", "RCTRL": "RCtrl",
    "LSHIFT": "LShift", "RSHIFT": "RShift", "LALT": "LAlt", "RALT": "RAlt",
    "INSERT": "Ins", "DELETE": "Del", "PAUSE": "Pause", "HOME": "Home", "END": "End",
    "MOUSE1": "M1", "MOUSE2": "M2", "MOUSE3": "M3", "MOUSE4": "M4", "MOUSE5": "M5",
    "WHEELUP": "WhUp", "WHEELDOWN": "WhDn", "NUMADD": "Num+",
    "NUMSUB": "Num-", "NUMMUL": "Num*", "NUMDIV": "Num/", "NUMDECIMAL": "Num.",
    "SEMICOLON": ";", "EQUALS": "=", "COMMA": ",", "MINUS": "-", "PERIOD": ".",
    "SLASH": "/", "GRAVE": "Grave", "LBRACKET": "[", "BACKSLASH": "\\",
    "RBRACKET": "]", "QUOTE": "'",
}


def run(module, *args):
    sys.argv = [module.__file__, *map(str, args)]
    module.main()


def label(key):
    return KEY_LABELS.get(key, key if key else "N/A")


def art(pack, bindings):
    designs = pack.designs()

    def keycap(key):
        if key in DIRECTIONS:
            return pack.keycap_arrow(DIRECTIONS[key])
        if key in MOUSE:
            return pack.mouse_button(MOUSE[key])
        text = label(key) if key != "SPACE" else "SPACE"
        return pack.keycap(text, wide=len(text) > 1)

    for symbol, button in BUTTONS.items():
        designs[symbol] = keycap(bindings.get(button, ""))

    for prefix, groups in (
        ("", {8: set(), 9: set(pack.DIRS), 10: {"up", "down"}, 11: {"left", "right"}}),
        ("Left", {17: None, 18: {"up", "down"}, 19: {"left", "right"}, 20: None, 58: None}),
    ):
        labels = {}
        for direction in pack.DIRS:
            key = bindings.get(prefix + direction.title(), "")
            if key != direction.upper():
                labels[direction] = label(key)
        for symbol, pressed in groups.items():
            designs[symbol] = pack.t_block(labels, pressed)
    return designs


def main():
    tools, archive, bindings_file, work, output = (Path(arg).resolve() for arg in sys.argv[1:])
    sys.path.insert(0, str(tools))
    import preparar

    game = work / "game"
    run(preparar, archive, game)
    os.environ["GTA_FONTES"] = str(game / "gfxfontlib_efigs.gfx")
    import gfx_build
    import rpf_patch
    import teclas_pc as pack
    from fonte_jogo import font, text_outline

    def fit_text(x, y, value, cap, family=pack.FAMILY_KEY, fill=pack.K):
        # Fit custom labels into the same key shapes, including the compact direction groups.
        glyphs = font(family).glyphs
        value = "".join(char for char in value if glyphs.get(char)) or "NA"
        outline = text_outline(family, value, cap / 0.7)
        limit = 17 if cap <= pack.CAP_MINI else 51
        width = outline["x1"] - outline["x0"]
        return original_text(x, y, value, cap * min(1, limit / max(width, 1)), family, fill)

    original_text = pack.text
    pack.text = fit_text
    bindings = dict(line.split("\t", 1) for line in bindings_file.read_text(encoding="utf-8").splitlines())
    svg = work / "svg"
    svg.mkdir()
    for symbol, body in art(pack, bindings).items():
        (svg / f"botao_{symbol:02d}.svg").write_text(pack.svg(body), encoding="utf-8")

    gfx = work / "input_icons.gfx"
    run(gfx_build, game / "input_icons.gfx", svg, gfx, "--tamanho-original")
    run(rpf_patch, archive, gfx, output)


if __name__ == "__main__":
    main()
