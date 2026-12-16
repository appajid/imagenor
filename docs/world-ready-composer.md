# World-Ready paragraph composition

Pagenor, Vectnor and Imagenor share the persisted `worldReady` composer id. Document text languages and direction are independent of the English interface.

Imagenor offers Single-line Composer (existing defaults) and World-Ready Paragraph Composer in the Paragraph panel and paragraph style options. `type.setStyle` accepts `composer: "worldReady"`. Old native documents retain the Single-line default; undo, paragraph ranges, named styles and `.ignr` saves retain the selected policy. Invalid composer values are rejected before mutation.

World-Ready balances rectangular paragraphs with bounded passes over already shaped text, preserves the greedy line count, and accounts for tall marks in automatic leading. Explicit leading is preserved. Point text, tabs, very long paragraphs and nonrectangular area type retain their existing flow; complex-script shaping and bidi remain enabled. Component caret slots inside Unicode editing graphemes are combined without losing Latin ligature caret positions.

No new fonts are bundled; glyph coverage depends on installed or supplied fonts. This implementation does not claim proprietary composer parity or kashida insertion. PSD interoperability retains existing metadata; the added composer policy is native document data.
