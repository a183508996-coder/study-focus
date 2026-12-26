#requires -Version 7.0
param([string]$Wix="wix")
$ErrorActionPreference="Stop"
$root=(Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$version=(Select-String -LiteralPath "$root/Cargo.toml" -Pattern '^version = "([0-9.]+)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
$base="Study-Focus-$version-Windows-x64"
$stage=Join-Path $root "target/installer/$version"
New-Item -ItemType Directory -Path $stage -Force | Out-Null
[IO.Compression.ZipFile]::ExtractToDirectory("$root/dist/$base.zip",$stage,$true)
$source=Join-Path $stage "Study-Focus-$version"
$components=foreach($file in Get-ChildItem $source -File -Recurse){
    $name=[IO.Path]::GetRelativePath($source,$file.FullName)
    $dir=switch([IO.Path]::GetDirectoryName($name)){
        '' {'INSTALLDIR'}
        'extension' {'EXTDIR'}
        'extension\icons' {'ICONDIR'}
        default {throw "Unknown package directory $_"}
    }
    $id='F'+($name -replace '[^a-zA-Z0-9]','_')
    $digest=[Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes("StudyFocus/$id"))
    $guid=[guid]::new([byte[]]$digest[0..15])
    $shortcut=''
    if($name -eq 'Study Focus.exe'){
        $shortcut='<Shortcut Id="StartMenu" Directory="ProgramMenuFolder" Name="Study Focus" Target="[INSTALLDIR]Study Focus.exe" WorkingDirectory="INSTALLDIR" Icon="AppIcon" />'
    }
    @"
<Component Id="$id" Directory="$dir" Guid="$guid">
<File Source="$name" />
$shortcut
<RegistryValue Root="HKCU" Key="Software\StudyFocus\Components" Name="$id" Type="integer" Value="1" KeyPath="yes"/>
</Component>
"@
}
@"
<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">
<Package Name="Study Focus" Version="$version" Manufacturer="Study Focus" UpgradeCode="19FC4C4F-E64D-42AF-B0F2-734FAAAE37D7" Scope="perUser" Language="1033">
<MajorUpgrade DowngradeErrorMessage="A newer version of Study Focus is installed."/>
<MediaTemplate EmbedCab="yes"/>
<Icon Id="AppIcon" SourceFile="$root/assets/app.ico"/>
<Property Id="ARPPRODUCTICON" Value="AppIcon"/>
<StandardDirectory Id="ProgramMenuFolder"/>
<StandardDirectory Id="LocalAppDataFolder">
<Directory Id="ProgramsDir" Name="Programs">
<Directory Id="INSTALLDIR" Name="Study Focus">
<Directory Id="EXTDIR" Name="extension"><Directory Id="ICONDIR" Name="icons"/></Directory>
</Directory></Directory></StandardDirectory>
<Feature Id="Main" Title="Study Focus">
$($components -join [Environment]::NewLine)
</Feature>
</Package>
</Wix>
"@ | Set-Content "$stage/package.wxs" -Encoding utf8NoBOM
& $Wix build "$stage/package.wxs" -arch x64 -bindpath $source -intermediateFolder "$stage/obj" -pdbtype none -o "$root/dist/$base.msi"
if($LASTEXITCODE){throw 'MSI build failed'}
$hash=(Get-FileHash "$root/dist/$base.msi").Hash.ToLowerInvariant()
"$hash  $base.msi" | Set-Content "$root/dist/$base.msi.sha256" -Encoding ascii
Get-Item "$root/dist/$base.msi"
