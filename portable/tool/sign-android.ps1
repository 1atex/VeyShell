# Run on a trusted Windows signing workstation, never in the build job.
# Supply the verified artifact's SHA256, Java 17 bin and Android build tools.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Apk,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedSha256,
    [Parameter(Mandatory)][string]$OutputApk,
    [Parameter(Mandatory)][string]$JavaBin,
    [Parameter(Mandatory)][string]$SignerClasspath,
    [switch]$Initialize
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS) { throw 'Local Windows signing only.' }
$apkPath = (Resolve-Path -LiteralPath $Apk).Path
if ((Get-FileHash -LiteralPath $apkPath -Algorithm SHA256).Hash -ne $ExpectedSha256) { throw 'Unexpected APK hash.' }
if (Test-Path -LiteralPath $OutputApk) { throw 'Choose a new output file.' }
$homeDir = Join-Path $env:LOCALAPPDATA 'VeyShell\AndroidSigning'
$vault = Join-Path $homeDir 'release.p12'
$secret = Join-Path $homeDir 'release.dpapi'
$pin = Join-Path $homeDir 'signer.sha256'
$java = Join-Path $JavaBin 'java.exe'
$keytool = Join-Path $JavaBin 'keytool.exe'
$toolArgs = @('-cp',$SignerClasspath,'com.android.apksigner.ApkSignerTool')
if ($Initialize) {
    if (Test-Path -LiteralPath $homeDir) { throw 'Signing directory exists. Never regenerate the signing identity.' }
    $dir = New-Item -ItemType Directory -Path $homeDir
    $acl = Get-Acl -LiteralPath $dir.FullName
    $acl.SetAccessRuleProtection($true,$false)
    $owner = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
      $owner, 'FullControl','ContainerInherit,ObjectInherit','None','Allow'))
    Set-Acl -LiteralPath $dir.FullName -AclObject $acl
    $bytes = [byte[]]::new(40)
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
    $password = ConvertTo-SecureString -String ([Convert]::ToBase64String($bytes)) -AsPlainText -Force
    [array]::Clear($bytes,0,$bytes.Length)
    ConvertFrom-SecureString $password | Set-Content -LiteralPath $secret -Encoding ascii
}
$password = ConvertTo-SecureString (Get-Content -LiteralPath $secret -Raw).Trim()
$ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($password)
$tmp = [IO.Path]::GetFullPath($OutputApk) + '.' + [guid]::NewGuid().ToString('N') + '.apk'
try {
    $env:VEY_LOCAL_APK_STORE = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($ptr)
    if ($Initialize) {
        & $keytool -genkeypair -storetype PKCS12 -keystore $vault -storepass:env VEY_LOCAL_APK_STORE -alias veyshell -keyalg RSA -keysize 4096 -sigalg SHA256withRSA -validity 12000 -dname 'CN=VeyShell Android'
        if ($LASTEXITCODE) {throw 'Key generation failed.'}
        $cert = Join-Path $homeDir 'signer.der'
        & $keytool -exportcert -alias veyshell -keystore $vault -storepass:env VEY_LOCAL_APK_STORE -file $cert
        if ($LASTEXITCODE) {throw 'Certificate export failed.'}
        (Get-FileHash -LiteralPath $cert -Algorithm SHA256).Hash | Set-Content -LiteralPath $pin -Encoding ascii
    }
    $fingerprint = (Get-Content -LiteralPath $pin -Raw).Trim()
    if ($fingerprint -notmatch '^[a-f0-9]{64}$') { throw 'Missing certificate fingerprint.' }
    & $java @toolArgs sign --ks $vault --ks-key-alias veyshell --ks-pass env:VEY_LOCAL_APK_STORE --v4-signing-enabled false --out $tmp $apkPath
    if ($LASTEXITCODE) { throw 'APK signing failed.' }
    $proof = & $java @toolArgs verify --verbose --print-certs $tmp
    if ($LASTEXITCODE -or $proof -notcontains "Signer #1 certificate SHA-256 digest: $fingerprint" -or $proof -notcontains 'Number of signers: 1') { throw 'Unexpected APK signer.' }
    Move-Item -LiteralPath $tmp -Destination $OutputApk
    Write-Output "Certificate SHA256 $fingerprint"
    Get-FileHash -LiteralPath $OutputApk -Algorithm SHA256
} finally {
    [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr)
    $password.Dispose()
    Remove-Item Env:VEY_LOCAL_APK_STORE -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp }
}
