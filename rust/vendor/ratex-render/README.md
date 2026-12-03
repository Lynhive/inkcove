# RaTeX renderer 0.1.14

Source: <https://github.com/erweixin/RaTeX/tree/08cae05377938391117913ca4f278e6a3ffb6a8a/crates/ratex-render>

`src/renderer.rs` is the published 0.1.14 source, under the MIT license in
`LICENSE`. The local change exposes its existing raster stage as
`render_to_rgba`, returning tightly packed premultiplied RGBA bytes. The original
`render_to_png` API uses the same stage and remains available for image export.
The manifest includes the library dependencies and enables embedded test fonts
for the standalone pixel-equivalence test. The vendored target builds the library.

Keep the raw pixel API small when updating the locked upstream version. Renderer
output equivalence, explicit formula colors, transparency, and Direct2D channel
order are covered by the application's math layout and bitmap tests.
