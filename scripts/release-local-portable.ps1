<#
.SYNOPSIS
    Builds and locally Authenticode-signs a Windows portable package of aPaste.

.DESCRIPTION
    Runs `nsh check` and `nsh package --target windows`, creates or reuses a local
    self-signed Code Signing certificate in Cert:\CurrentUser\My, signs all native
    executables/DLLs under `.nsh\out\aPaste`, exports the public `.cer` certificate,
    and packages the signed portable directory into a versioned `.zip` archive.

.PARAMETER CertSubject
    Subject name of the local self-signed Code Signing certificate to reuse or create.
    Defaults to "CN=aPaste Local Code Signing".

.PARAMETER CertThumbprint
    Optional thumbprint of an existing Code Signing certificate in Cert:\CurrentUser\My.
    When provided, this certificate is used instead of looking up or creating by CertSubject.

.PARAMETER TimestampServer
    RFC3161 / Authenticode timestamp server URL. Defaults to "http://timestamp.digicert.com".

.PARAMETER NoTimestamp
    Skip timestamping when signing (useful in offline environments).

.PARAMETER SkipCheck
    Skip `nsh check` before packaging.

.PARAMETER SkipBuild
    Skip `nsh check` and `nsh package --target windows`, and directly re-sign and
    re-package the existing `.nsh\out\aPaste` directory.

.PARAMETER TrustCert
    Import the exported public `.cer` certificate into CurrentUser\Root and
    CurrentUser\TrustedPublisher (Windows will show a confirmation prompt for Root).

.PARAMETER OutputDir
    Directory where the signed `.zip` and `.cer` are written. Defaults to `.nsh\out`.

.EXAMPLE
    .\scripts\release-local-portable.ps1
    Full build, sign, and package of the local portable zip.

.EXAMPLE
    .\scripts\release-local-portable.ps1 -SkipBuild -TrustCert
    Re-sign and re-package the existing build and trust the local certificate on this machine.
#>
[CmdletBinding()]
param(
    [string]$CertSubject = "CN=aPaste Local Code Signing",
    [string]$CertThumbprint = "",
    [string]$TimestampServer = "http://timestamp.digicert.com",
    [switch]$NoTimestamp,
    [switch]$SkipCheck,
    [switch]$SkipBuild,
    [switch]$TrustCert,
    [string]$OutputDir = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $repoRoot

try {
    # Ensure nsh is discoverable even if the shell PATH was not refreshed
    if (-not (Get-Command nsh -ErrorAction SilentlyContinue)) {
        foreach ($candidate in @(
            (Join-Path $env:LOCALAPPDATA "nsh\bin"),
            (Join-Path $env:USERPROFILE ".nsh\bin")
        )) {
            if (Test-Path (Join-Path $candidate "nsh.exe")) {
                $env:PATH = "$candidate;$env:PATH"
                break
            }
        }
    }

    $nshJsonPath = Join-Path $repoRoot "nsh.json"
    if (-not (Test-Path $nshJsonPath)) {
        throw "nsh.json not found at $nshJsonPath"
    }
    $nshConfig = Get-Content -Path $nshJsonPath -Raw | ConvertFrom-Json
    $version = [string]$nshConfig.version
    if ([string]::IsNullOrWhiteSpace($version)) {
        throw "Failed to read 'version' from nsh.json"
    }

    Write-Host "==> aPaste local portable release (v$version)" -ForegroundColor Cyan

    if (-not $SkipBuild) {
        if (-not (Get-Command nsh -ErrorAction SilentlyContinue)) {
            throw "nsh CLI not found in PATH. Install it via: irm https://nsh.dev/install.ps1 | iex"
        }

        if (-not $SkipCheck) {
            Write-Host "==> Running nsh check..." -ForegroundColor Cyan
            & nsh check
            if ($LASTEXITCODE -ne 0) {
                throw "nsh check failed with exit code $LASTEXITCODE"
            }
        }

        Write-Host "==> Running nsh package --target windows..." -ForegroundColor Cyan
        & nsh package --target windows
        if ($LASTEXITCODE -ne 0) {
            throw "nsh package --target windows failed with exit code $LASTEXITCODE"
        }
    } else {
        Write-Host "==> Skipping build (-SkipBuild)" -ForegroundColor Yellow
    }

    $portableDir = Join-Path $repoRoot ".nsh\out\aPaste"
    $exePath = Join-Path $portableDir "aPaste.exe"
    $runtimeBundle = Join-Path $portableDir "nsh\bundle.nshc"

    if (-not (Test-Path $exePath)) {
        throw "Packaged executable not found: $exePath"
    }
    if (-not (Test-Path $runtimeBundle)) {
        throw "Runtime bundle not found: $runtimeBundle (refusing to package bare aPaste.exe without nsh/ runtime)"
    }

    # Resolve or create Code Signing certificate
    $cert = $null
    if (-not [string]::IsNullOrWhiteSpace($CertThumbprint)) {
        $normalized = ($CertThumbprint -replace "\s+", "").ToUpperInvariant()
        $cert = Get-ChildItem "Cert:\CurrentUser\My\$normalized" -ErrorAction SilentlyContinue
        if (-not $cert) {
            throw "Certificate with thumbprint '$normalized' not found in Cert:\CurrentUser\My"
        }
        Write-Host "==> Using specified certificate: $($cert.Subject) ($($cert.Thumbprint))" -ForegroundColor Cyan
    } else {
        $cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert -ErrorAction SilentlyContinue |
            Where-Object { $_.Subject -eq $CertSubject -and $_.NotAfter -gt (Get-Date).AddDays(7) } |
            Sort-Object NotAfter -Descending |
            Select-Object -First 1

        if (-not $cert) {
            Write-Host "==> Creating self-signed Code Signing certificate ($CertSubject)..." -ForegroundColor Cyan
            $cert = New-SelfSignedCertificate `
                -Type CodeSigningCert `
                -Subject $CertSubject `
                -FriendlyName ($CertSubject -replace "^CN=", "") `
                -KeyAlgorithm RSA `
                -KeyLength 2048 `
                -HashAlgorithm SHA256 `
                -NotAfter (Get-Date).AddYears(3) `
                -CertStoreLocation "Cert:\CurrentUser\My"
            Write-Host "    Created cert thumbprint: $($cert.Thumbprint)" -ForegroundColor Green
        } else {
            Write-Host "==> Reusing certificate: $($cert.Subject) ($($cert.Thumbprint))" -ForegroundColor Cyan
        }
    }

    if ([string]::IsNullOrWhiteSpace($OutputDir)) {
        $resolvedOutputDir = (Resolve-Path (Join-Path $repoRoot ".nsh\out")).Path
    } else {
        if (-not (Test-Path $OutputDir)) {
            New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
        }
        $resolvedOutputDir = (Resolve-Path $OutputDir).Path
    }

    # Export public certificate (.cer)
    $cerPath = Join-Path $resolvedOutputDir "aPaste-local-signing.cer"
    Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null

    if ($TrustCert) {
        Write-Host "==> Importing public certificate into CurrentUser\Root and CurrentUser\TrustedPublisher..." -ForegroundColor Cyan
        Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\CurrentUser\Root" | Out-Null
        Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\CurrentUser\TrustedPublisher" | Out-Null
    }

    # Sign all .exe and .dll binaries inside the portable directory
    $targets = @(Get-ChildItem -Path $portableDir -Recurse -File -Include *.exe,*.dll)
    if ($targets.Count -eq 0) {
        throw "No .exe or .dll files found under $portableDir"
    }

    foreach ($file in $targets) {
        Write-Host "==> Signing $($file.FullName)..." -ForegroundColor Cyan
        $sig = $null
        if (-not $NoTimestamp -and -not [string]::IsNullOrWhiteSpace($TimestampServer)) {
            $sig = Set-AuthenticodeSignature `
                -FilePath $file.FullName `
                -Certificate $cert `
                -HashAlgorithm SHA256 `
                -TimestampServer $TimestampServer

            if ($sig.Status -notin @("Valid", "UnknownError")) {
                Write-Warning "Timestamped signing returned status '$($sig.Status)' ($($sig.StatusMessage)); retrying without timestamp server..."
                $sig = $null
            }
        }

        if (-not $sig) {
            $sig = Set-AuthenticodeSignature `
                -FilePath $file.FullName `
                -Certificate $cert `
                -HashAlgorithm SHA256
        }

        if ($sig.Status -notin @("Valid", "UnknownError")) {
            throw "Failed to sign $($file.FullName): Status=$($sig.Status), Message=$($sig.StatusMessage)"
        }
        Write-Host "    Status: $($sig.Status) ($($sig.StatusMessage))" -ForegroundColor Green
    }

    # Package signed portable directory into a versioned zip
    $zipPath = Join-Path $resolvedOutputDir "aPaste-$version-windows-x86_64-portable-signed.zip"
    if (Test-Path $zipPath) {
        Remove-Item -Path $zipPath -Force
    }

    Write-Host "==> Packaging $zipPath..." -ForegroundColor Cyan
    Compress-Archive -Path (Join-Path $portableDir "*") -DestinationPath $zipPath -CompressionLevel Optimal

    # Final verification summary
    $finalSig = Get-AuthenticodeSignature -FilePath $exePath
    $exeHash = (Get-FileHash -Path $exePath -Algorithm SHA256).Hash
    $zipItem = Get-Item -Path $zipPath
    $zipHash = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash

    Write-Host ""
    Write-Host "=== Local Portable Release Summary ===" -ForegroundColor Green
    Write-Host "Version      : $version"
    Write-Host "Portable Dir : $portableDir"
    Write-Host "Executable   : $exePath"
    Write-Host "  SHA256     : $exeHash"
    Write-Host "  Signature  : $($finalSig.Status) ($($finalSig.SignerCertificate.Subject))"
    Write-Host "  Thumbprint : $($finalSig.SignerCertificate.Thumbprint)"
    if ($finalSig.TimeStamperCertificate) {
        Write-Host "  Timestamp  : $($finalSig.TimeStamperCertificate.Subject)"
    }
    Write-Host "Portable Zip : $zipPath ($([math]::Round($zipItem.Length / 1MB, 2)) MB)"
    Write-Host "  SHA256     : $zipHash"
    Write-Host "Public Cert  : $cerPath"

    if ($finalSig.Status -eq "UnknownError") {
        Write-Host ""
        Write-Host "Tip: To trust this local certificate on this machine (changes status to Valid), run:" -ForegroundColor Yellow
        Write-Host "  .\scripts\release-local-portable.ps1 -SkipBuild -TrustCert" -ForegroundColor Yellow
    }
}
finally {
    Pop-Location
}
