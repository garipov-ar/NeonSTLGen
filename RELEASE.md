# Windows release checklist

## Release notes for v0.2.0

**NeonSTLGen 0.2.0 · Design. Print. Illuminate.**

Fit the parts of a lightbox on one bed before exporting a 3MF. The new layout checks the size of each part and keeps a 12 mm gap between parts. If the set is too large, the existing file stays intact. You can still export individual STLs.

Choose the Windows x64 ZIP for the app, bilingual quick start, license and AO.3mf sample. Extract it before running. For the app alone, download `NeonSTLGen-0.2.0-windows-x64.exe` and compare its SHA-256 with the accompanying checksum. English is the default. Choose **Русский** at the top of the left panel for Russian. The app remembers your choice.

The AO sample was sliced on a 220 × 220 mm bed in Anycubic Slicer Next 2.0.0.7. Physical fit remains untested. The sample omits the 5 mm wire hole because it would intersect the walls. The app now warns when a hole cannot fit.

[English guide](https://github.com/garipov-ar/NeonSTLGen/blob/v0.2.0/README.md) · [Русская инструкция](https://github.com/garipov-ar/NeonSTLGen/blob/v0.2.0/README_RU.md) · [Report an issue](https://github.com/garipov-ar/NeonSTLGen/issues)

## Maintainer checks before publishing

- [ ] Review the diff, including the existing layout changes. Include Cargo.lock, build.rs and assets. Confirm branding rights and version. Keep v0.1.0 intact.
- [ ] Run `./scripts/package.ps1` from PowerShell on Windows x64 with the default Cargo target directory. Confirm a green Windows workflow on the intended commit. The workflow only uploads artifacts.
- [ ] Test the actual release artifact on clean Windows. Check Explorer and window icons, startup, the help panel and both export buttons. Test a Cyrillic string and the supplied SVG.
- [x] Import and slice three objects on a 220 × 220 mm plate in Anycubic Slicer Next.
- [ ] Verify first layer and lid fit when filament is available. Keep the untested-fit disclosure until then.
- [ ] Date the changelog and update both guides. Build the final commit, verify the checksum of that build and retest the downloaded artifact.
- [ ] After approval, create a draft for the verified commit with the matching tag. Attach the EXE, ZIP, both checksums and license. Use absolute guide links in the release description. Confirm downloads before announcing it.

## Reproduce the AO sample

```powershell
$env:NEON_SAMPLE_DIR = (New-Item -ItemType Directory -Force target/qa).FullName
cargo test --release --locked fit_and_export_lightbox_on_220mm_bed
Remove-Item Env:NEON_SAMPLE_DIR
Get-FileHash target/dist/*.exe -Algorithm SHA256
```

The sample overwrites target/qa/AO.3mf. With Arial on the development machine, the three heights were 28, 27 and 1 mm. All vertices were inside the plate with at least 9.5 mm to spare. Anycubic Slicer Next 2.0.0.7 reported three manifold meshes via `--info`. It also logged `Unable to create exclude triangles` for both this sample and its bundled flowrate-test-pass1.3mf. The original sample also had 27 and 65 open edges despite the manifold flags. After the fix, the 5 mm bore is omitted with a warning. All three meshes have zero unmatched edges. Anycubic Kobra 2 Pro 0.4 mm imported and sliced the set on one 220 × 220 mm plate without GUI warnings (140 layers).
