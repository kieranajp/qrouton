# Bundled fonts

These static TrueType files are unmodified, except Qrouton Grotesk. Run `qrouton-window --font-licenses` to print the three copyright and licence notices included with the binary, followed by those of the language definitions that colour code.

- [Space Grotesk 2.000](https://github.com/floriankarsten/space-grotesk/tree/03507d024a01282884232081fc6011c09ff4e849/fonts/ttf/static) Medium and Bold, [SemiBold from Google Fonts v22](https://fonts.gstatic.com/s/spacegrotesk/v22/V8mQoQDjQSkFtoMM3T6r8E7mF71Q-gOoraIAEj42Vksj.ttf), [SIL OFL 1.1](SpaceGrotesk-OFL.txt).
- [JetBrains Mono 2.304](https://github.com/JetBrains/JetBrainsMono/tree/v2.304/fonts/ttf) Regular, Medium, SemiBold and Bold, [SIL OFL 1.1](JetBrainsMono-OFL.txt).
- [Inter 4.1](https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip) Regular, Medium, SemiBold, Italic and SemiBold Italic from `extras/ttf`, [SIL OFL 1.1](Inter-OFL.txt). Linux prefers Adwaita Sans if GPUI resolves distinct regular, medium, semibold and italic faces. It falls back to bundled Inter and then the system font. macOS uses the system font.

## Qrouton Grotesk

`QroutonGrotesk-Bold.ttf` is a modified copy of `SpaceGrotesk-Bold.ttf`, for headings that the design sets with tighter letters. GPUI has no letter-spacing. Each letter advances 25 units less, which is 2.5 percent of the text size. Outlines, kerning and features are unchanged. It has its own name so it can't clash with an installed Space Grotesk, and it stays under the same [SIL OFL 1.1](SpaceGrotesk-OFL.txt).

To rebuild it, run this from this folder. The output is repeatable.

```sh
uv run --no-project --with fonttools==4.69.1 python -I tighten.py SpaceGrotesk-Bold.ttf QroutonGrotesk-Bold.ttf
```
