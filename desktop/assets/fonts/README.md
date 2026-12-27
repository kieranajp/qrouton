# Bundled fonts

These static TrueType files are unmodified. Run `qrouton-gpui --font-licenses` to print the three copyright and licence notices included with the binary.

- [Space Grotesk 2.000](https://github.com/floriankarsten/space-grotesk/tree/03507d024a01282884232081fc6011c09ff4e849/fonts/ttf/static) Medium and Bold, [SemiBold from Google Fonts v22](https://fonts.gstatic.com/s/spacegrotesk/v22/V8mQoQDjQSkFtoMM3T6r8E7mF71Q-gOoraIAEj42Vksj.ttf), [SIL OFL 1.1](SpaceGrotesk-OFL.txt).
- [JetBrains Mono 2.304](https://github.com/JetBrains/JetBrainsMono/tree/v2.304/fonts/ttf) Regular, Medium, SemiBold and Bold, [SIL OFL 1.1](JetBrainsMono-OFL.txt).
- [Inter 4.1](https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip) Regular, Medium, SemiBold, Italic and SemiBold Italic from `extras/ttf`, [SIL OFL 1.1](Inter-OFL.txt). Linux prefers Adwaita Sans if GPUI resolves distinct regular, medium, semibold and italic faces. It falls back to bundled Inter and then the system font. macOS uses the system font.
