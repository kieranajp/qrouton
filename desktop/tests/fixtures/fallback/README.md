# Fallback test fonts

Three made-up fonts of plain boxes, so the tests need no installed font.

- `TestEmoji.ttf` draws red squares from an `sbix` table, the format of Apple Color Emoji. It joins one family, skin tone, flag, keycap and heart. Each is 1.25 em wide.
- `TestSans.ttf` has a few Chinese characters at 1 em and Hebrew, Arabic and Tamil letters at 0.5 em. It says it can shape the last two.
- `Sans.ttf` has a rocket without colour and Arabic and Tamil letters it cannot shape. It must lose to the other two.

The first two also cover digits, spaces and some Latin. Those must still come from the bundled fonts. They were written with fontTools and contain no other font's data.
