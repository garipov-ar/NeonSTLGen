![NeonSTLGen — Design. Print. Illuminate.](assets/branding/banner.png)

# NeonSTLGen

**Design. Print. Illuminate.** Turn lettering or an SVG outline into a printable lightbox. Export separate STL files for different materials or place the parts together in one 3MF project.

[Download for Windows](https://github.com/garipov-ar/NeonSTLGen/releases/latest) · [Русский](README_RU.md) · [Share a print or report a bug](https://github.com/garipov-ar/NeonSTLGen/issues/new/choose)

Download the ZIP under **Assets** for the app, a quick start and the AO.3mf sample. Extract it and run the EXE. You can also download the EXE alone. English is the default. Select **English** or **Русский** at the top left. The app remembers your choice.

## Choose a construction

| Mode | Output | Typical use |
| --- | --- | --- |
| Three-part lightbox | Shell, reflector insert and diffuser lid | Print an opaque exterior and a light interior separately |
| Two-part box | Shell with a built-in ledge and a lid | Reduce the number of printed parts |
| Solid | One solid extrusion | Make raised lettering without a cavity |

## Make a first sample

1. Choose **Text + Font** (Текст + Шрифт), enter `AO` and select Arial. Alternatively, select **SVG file** (SVG-файл) and load [Neon N](assets/branding/logo.svg). Convert text and strokes to outlined paths before importing artwork.
2. Keep the three-part mode and set your bed dimensions. **Fit to bed** (Вписать в стол) fits one outline. In 0.2.0, **Fit 3MF set to bed** (Вписать комплект 3MF в стол) fits the set with a 5 mm target margin.
3. Choose **Output folder...** (Папка сохранения...). Use **Export STL** (Сгенерировать STL) for separate files or **Export 3MF project** (Проект .3mf (слайсер)) for a combined project.
4. Open the export in your slicer. Check the printer profile, part orientation, bed limits and layer preview. Print a small fit sample before scaling up.

### If the parts do not fit

The 0.2.0 layout leaves 12 mm between parts without rotating or resizing them during export. If the set is too large, the app leaves the existing 3MF untouched. Reduce the height or print individual STLs. For a tight lid, test a slightly larger clearance. Thin strokes can disappear when hollowed out.

If the wire hole would intersect a wall, the app exports without it and displays a warning. Try a smaller hole or a bolder font.

## Build on Windows x64

Install [Rust stable](https://rustup.rs/) with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. The text tests use Arial from the Windows Fonts folder.

```powershell
git clone https://github.com/garipov-ar/NeonSTLGen.git
cd NeonSTLGen
cargo test --release --locked
cargo build --release --locked
```

`target/release/neon_stl_gen.exe` · [MIT](LICENSE) · [Changelog](CHANGELOG.md) · [Roadmap](ROADMAP.md) · [Boosty](https://boosty.to/garipov_aidar/donate)
