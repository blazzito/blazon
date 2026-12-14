# Publica una versión de Blazon en GitHub Releases (blazzito/blazon).
#
#   .\scripts\release.ps1
#
# Antes: subir la versión en Cargo.toml (la del workspace), escribir su sección
# "## <versión>" en CHANGELOG.md (español) y CHANGELOG.en.md (inglés), hacer
# commit y push a main. Las notas del release son las dos secciones; la app
# enseña la española. -Notes las reemplaza.
#
# Compila el instalador, lo firma con %USERPROFILE%\.tauri\blazon.key (nunca
# entra en git), genera latest.json (lo que lee "Buscar actualizaciones") y crea
# el release v<versión> en el commit actual.
#
# Con -Local solo compila y firma, sin mirar ni tocar GitHub. Queda en
# target\release\bundle.
#
# Necesita NSIS (el que descarga Tauri sirve) y Node.js, para firmar con
# @tauri-apps/cli.
param(
    [string]$Notes = "",
    [switch]$Local
)
$ErrorActionPreference = "Stop"
$repo = "blazzito/blazon"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $key = Join-Path $env:USERPROFILE ".tauri\blazon.key"
    if (-not (Test-Path $key)) { throw "No está la clave de firma en $key" }

    $makensis = Get-ChildItem "$env:LOCALAPPDATA\tauri\NSIS*\makensis.exe", "${env:ProgramFiles(x86)}\NSIS\makensis.exe" -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty FullName
    if (-not $makensis) { throw "Falta NSIS (winget install NSIS.NSIS)." }

    $version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value
    $tag = "v$version"

    # --- Notas: la sección "## <versión>" de CHANGELOG.md y CHANGELOG.en.md ----
    function Get-Section([string]$file) {
        $path = Join-Path $root $file
        if (-not (Test-Path $path)) { return "" }
        $lines = [System.IO.File]::ReadAllLines($path, [System.Text.Encoding]::UTF8)
        $section = New-Object System.Collections.Generic.List[string]
        $inside = $false
        foreach ($line in $lines) {
            if ($line -match '^##\s+(.+?)\s*$') {
                if ($inside) { break }
                $inside = ($Matches[1] -eq $version)
                continue
            }
            if ($inside) { $section.Add($line) }
        }
        return ($section -join "`n").Trim()
    }
    if (-not $Notes) {
        $es = Get-Section "CHANGELOG.md"
        $en = Get-Section "CHANGELOG.en.md"
        if (-not $es) { throw "CHANGELOG.md no tiene notas para la versión $version (## $version)." }
        if (-not $en) { throw "CHANGELOG.en.md no tiene notas para la versión $version (## $version)." }
        # Las dos: español y, debajo, inglés.
        $Notes = "$es`n`n---`n`n$en"
    }

    if (-not $Local) {
        # --- El release sale del commit que ya está en GitHub -----------------------
        if (git status --porcelain) { throw "Hay cambios sin commit." }
        git fetch --quiet origin
        if ($LASTEXITCODE -ne 0) { throw "No se pudo consultar GitHub (git fetch)." }
        $head = (git rev-parse HEAD).Trim()
        $remote = (git rev-parse origin/main).Trim()
        if ($head -ne $remote) { throw "HEAD ($head) no es origin/main ($remote): haz push o actualiza primero." }

        # --- Token de blazzito solo mientras corre el script --------------------------
        $token = (gh auth token -u blazzito)
        if ($LASTEXITCODE -ne 0 -or -not $token) { throw "No hay sesión de gh para blazzito (gh auth login)." }
        $env:GH_TOKEN = $token.Trim()

        # gh escribe en stderr si el release no existe: con "Stop", PowerShell 5.1
        # lo convertiría en excepción, así que aquí se relaja.
        $ErrorActionPreference = "Continue"
        gh release view $tag --repo $repo 2>&1 | Out-Null
        $exists = ($LASTEXITCODE -eq 0)
        $ErrorActionPreference = "Stop"
        if ($exists) { throw "El release $tag ya existe." }
    }

    # --- Compilar ------------------------------------------------------------
    # Los mensajes de error de Rust guardan dónde estaba cada archivo al compilar:
    # se cambia esa ruta, que lleva el nombre del usuario de Windows.
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        "--remap-path-prefix=$(Join-Path $env:USERPROFILE '.rustup')=rustup"
        "--remap-path-prefix=$cargoHome=cargo"
        "--remap-path-prefix=$root=blazon"
    ) -join [char]0x1f
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "Falló la compilación." }
    $bytes = [System.IO.File]::ReadAllBytes((Join-Path $root "target\release\blazon.exe"))
    foreach ($encoding in [System.Text.Encoding]::GetEncoding(28591), [System.Text.Encoding]::Unicode) {
        if ($encoding.GetString($bytes).IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw "El ejecutable lleva dentro la ruta $env:USERPROFILE."
        }
    }
    $bundle = Join-Path $root "target\release\bundle"
    New-Item -ItemType Directory -Force $bundle | Out-Null
    $setupName = "Blazon_${version}_x64-setup.exe"
    $setup = Join-Path $bundle $setupName
    & $makensis /V2 "/DVERSION=$version" "/DEXE=$root\target\release\blazon.exe" `
        "/DICON=$root\app\assets\blazon.ico" "/DOUT=$setup" (Join-Path $PSScriptRoot "installer.nsi")
    if ($LASTEXITCODE -ne 0) { throw "Falló el instalador." }

    # --- Firmar (la clave no tiene contraseña) ---------------------------------
    # En variables de entorno: PowerShell 5.1 se come los argumentos vacíos.
    $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $key
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
    $ErrorActionPreference = "Continue"
    npx --yes "@tauri-apps/cli@2" signer sign $setup --password= | Out-Null
    $signed = ($LASTEXITCODE -eq 0)
    $ErrorActionPreference = "Stop"
    $sig = "$setup.sig"
    if (-not $signed -or -not (Test-Path $sig)) { throw "No se generó la firma $sig" }
    # Tauri la guarda en base64; Blazon lee el texto de minisign.
    $signature = [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String((Get-Content $sig -Raw).Trim()))

    $latest = [ordered]@{
        version   = $version
        notes     = $Notes
        pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ", [cultureinfo]::InvariantCulture)
        platforms = [ordered]@{
            "windows-x86_64" = [ordered]@{
                signature = $signature
                url       = "https://github.com/$repo/releases/download/$tag/$setupName"
            }
        }
    }
    $latestPath = Join-Path $bundle "latest.json"
    # UTF-8 sin BOM (el actualizador lee JSON estricto).
    [System.IO.File]::WriteAllText($latestPath, ($latest | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding $false))

    # Las notas van en un archivo: PowerShell 5.1 parte los argumentos con
    # comillas dobles al pasarlos a un programa externo.
    $notesPath = Join-Path $bundle "release-notes.md"
    [System.IO.File]::WriteAllText($notesPath, $Notes, (New-Object System.Text.UTF8Encoding $false))
    if ($Local) { Write-Host "Listo, sin publicar: $bundle"; return }
    gh release create $tag $setup $latestPath --repo $repo --target $head --title "Blazon $version" --notes-file $notesPath
    if ($LASTEXITCODE -ne 0) { throw "No se pudo crear el release." }
    Write-Host "Publicado: https://github.com/$repo/releases/tag/$tag"
}
finally {
    Remove-Item env:GH_TOKEN, env:CARGO_ENCODED_RUSTFLAGS, env:TAURI_SIGNING_PRIVATE_KEY_PATH, env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
    Pop-Location
}
