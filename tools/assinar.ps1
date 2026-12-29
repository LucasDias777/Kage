# Assina os arquivos com o certificado do Lucas Dias, guardado no Windows da conta dele.
# uso: assinar.ps1 <arquivo> [<arquivo>...]
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Files)
$ErrorActionPreference = 'Stop'
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
    Where-Object { $_.Subject -eq 'CN=Lucas Dias' -and $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date) } |
    Sort-Object NotAfter -Descending | Select-Object -First 1
if (-not $cert) { throw 'Falta o certificado "Lucas Dias" nesta conta do Windows.' }
$signtool = Get-Item "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" | Sort-Object FullName | Select-Object -Last 1
if (-not $signtool) { throw 'Falta o signtool, do SDK do Windows.' }
foreach ($file in $Files) {
    $sign = @('sign', '/q', '/sha1', $cert.Thumbprint, '/fd', 'sha256', '/d', 'Kage')
    # O carimbo de hora mantém a assinatura válida depois que o certificado vencer. Vai só um resumo dela.
    & $signtool.FullName @sign /tr 'http://timestamp.digicert.com' /td sha256 $file
    if ($LASTEXITCODE -ne 0) {
        Write-Warning "Sem carimbo de hora: $file"
        & $signtool.FullName @sign $file
        if ($LASTEXITCODE -ne 0) { throw "Não assinou: $file" }
    }
    $mark = Get-AuthenticodeSignature -LiteralPath $file
    if ($mark.SignerCertificate.Thumbprint -ne $cert.Thumbprint -or $mark.Status -in 'NotSigned', 'HashMismatch') { throw "A assinatura não ficou certa: $file" }
    "Assinado: $file"
}
