$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot/.."
try {
    $metadata = cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $version = $metadata.packages[0].version
    if ($env:GITHUB_REF_TYPE -eq 'tag' -and $env:GITHUB_REF_NAME -ne "v$version") {
        throw 'Git tag must match Cargo.toml'
    }
    $sample = New-Item -ItemType Directory -Force target/package-sample
    $previous = $env:NEON_SAMPLE_DIR
    try {
        $env:NEON_SAMPLE_DIR = $sample.FullName
        cargo test --release --locked
        if ($LASTEXITCODE) { throw 'Tests failed' }
    } finally {
        $env:NEON_SAMPLE_DIR = $previous
    }
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Build failed' }
    $name = "NeonSTLGen-$version-windows-x64.exe"
    New-Item -ItemType Directory -Force target/dist | Out-Null
    Copy-Item "$($metadata.target_directory)/release/neon_stl_gen.exe" "target/dist/$name"
    $hash = (Get-FileHash "target/dist/$name" -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content "target/dist/$name.sha256" "$hash  $name" -Encoding ascii
    Copy-Item LICENSE target/dist/
    $zip = [IO.Path]::ChangeExtension($name, 'zip')
    Compress-Archive -LiteralPath "target/dist/$name", 'LICENSE', 'QUICKSTART.txt', "$sample/AO.3mf" -DestinationPath "target/dist/$zip" -Force
    $zipHash = (Get-FileHash "target/dist/$zip" -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content "target/dist/$zip.sha256" "$zipHash  $zip" -Encoding ascii
} finally {
    Pop-Location
}
