use std::fs;
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Package {
    Zadig,
    LibusbK,
}

impl Package {
    pub const ALL: [Self; 2] = [Self::Zadig, Self::LibusbK];

    pub fn version(self) -> &'static str {
        match self {
            Self::Zadig => "2.9",
            Self::LibusbK => "3.1.0.0",
        }
    }

    pub fn cached(self) -> bool {
        self.local_path()
            .and_then(fs::read)
            .and_then(|bytes| crate::proxy::hash(&bytes))
            .is_ok_and(|hash| hash == self.download().2)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Zadig => "Zadig 2.9",
            Self::LibusbK => "libusbK 3.1.0.0",
        }
    }

    pub fn url(self) -> &'static str {
        self.download().0
    }

    pub fn local_path(self) -> io::Result<PathBuf> {
        Ok(crate::manager_data()?
            .join("packages")
            .join(self.download().1))
    }

    fn download(self) -> (&'static str, &'static str, &'static str) {
        // The Zadig hash matches the reference package and the libwdi release asset.
        match self {
            Self::Zadig => (
                "https://github.com/pbatard/libwdi/releases/download/v1.5.1/zadig-2.9.exe",
                "zadig-2.9.exe",
                "4ECAA95DF3DA3621486A043AEF8B3050B8BAFE7C901402871E816229EF82039B",
            ),
            Self::LibusbK => (
                "https://github.com/mcuee/libusbk/releases/download/V3.1.0.0/libusbK-3.1.0.0-bin.7z",
                "libusbK-3.1.0.0-bin.7z",
                "38605D8D5A86F408A4B7BEC60F6D4A096050EEE72F89A63A8D5BE125252D3FE7",
            ),
        }
    }
}

pub struct Prepared {
    pub package: Package,
    workspace: PathBuf,
    executable: PathBuf,
    sha256: String,
    pub signature: String,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        // This is the unique directory created by prepare(), never a user-supplied path.
        let _ = fs::remove_dir_all(&self.workspace);
    }
}

fn powershell(script: &str) -> Command {
    let mut command = windows_tool("WindowsPowerShell\\v1.0\\powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    command
}

pub(crate) fn windows_tool(name: &str) -> Command {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut command = Command::new(root.join("System32").join(name));
    command.creation_flags(0x0800_0000);
    command
}

pub fn configure_xrite_interface() -> io::Result<i32> {
    let mut child = powershell(
        "& ([scriptblock]::Create([Console]::In.ReadToEnd())); exit $LASTEXITCODE",
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()?;
    let write = child.stdin.take().expect("piped stdin").write_all(
        include_str!("../../tools/set_legacy_interface.ps1").as_bytes(),
    );
    let status = child.wait()?;
    write?;
    status.code().ok_or_else(|| io::Error::other("PowerShell did not return a status."))
}

fn checked(command: &mut Command) -> io::Result<String> {
    let output = command.output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let error = String::from_utf8_lossy(&output.stderr);
        Err(io::Error::other(if error.trim().is_empty() {
            format!("The installer exited with status {}.", output.status)
        } else {
            error.trim().to_owned()
        }))
    }
}

pub fn prepare(package: Package, source: Option<&Path>) -> io::Result<Prepared> {
    let root = std::env::temp_dir().join("OpenUSBIO-Manager");
    fs::create_dir_all(&root)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let workspace = root.join(format!("{}-{}", std::process::id(), timestamp.as_nanos()));
    fs::create_dir(&workspace)?;
    let mut prepared = Prepared {
        package,
        workspace,
        executable: PathBuf::new(),
        sha256: String::new(),
        signature: String::new(),
    };
    let (url, filename, expected) = package.download();
    let download = prepared.workspace.join(filename);
    prepared.executable = match package {
        Package::Zadig => download.clone(),
        Package::LibusbK => PathBuf::new(),
    };

    let local = package.local_path()?;
    if let Some(source) = source.or_else(|| {
        package.cached().then_some(local.as_path())
    }) {
        fs::copy(source, &download)?;
    } else {
        if let Some(directory) = local.parent() {
            fs::create_dir_all(directory)?;
        }
        checked(
            windows_tool("curl.exe")
                .args([
                    "--fail",
                    "--silent",
                    "--show-error",
                    "--location",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--max-time",
                    "90",
                    "--max-filesize",
                    "104857600",
                    "--output",
                ])
                .arg(&download)
                .arg(url),
        )
        .map_err(|error| {
            io::Error::other(format!(
            "{} could not be downloaded.\n{}\nPlace the verified file here and retry:\n{}\n{error}",
            package.name(), package.url(), local.display()
        ))
        })?;
    }
    let download_bytes = fs::read(&download)?;
    if crate::proxy::hash(&download_bytes)? != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The package SHA-256 does not match.",
        ));
    }
    let extract: &[&str] = match package {
        Package::Zadig => &[],
        Package::LibusbK => &[
            "libusbK-3.1.0.0-bin/bin/dll/amd64/libusbK.dll",
            "libusbK-3.1.0.0-bin/bin/dll/x86/libusbK.dll",
        ],
    };
    if !extract.is_empty() {
        checked(
            windows_tool("tar.exe")
                .arg("-xf")
                .arg(&download)
                .arg("-C")
                .arg(&prepared.workspace)
                .args(extract),
        )?;
    }
    if package == Package::LibusbK {
        let amd64 = runtime_dll(&prepared, crate::Architecture::X64);
        let x86 = runtime_dll(&prepared, crate::Architecture::X86);
        if crate::pe_architecture(&amd64, true)? != crate::Architecture::X64
            || crate::pe_architecture(&x86, true)? != crate::Architecture::X86
        {
            return Err(io::Error::other(
                "The archive contains a libusbK DLL of the wrong architecture.",
            ));
        }
    } else {
        prepared.sha256 = crate::proxy::hash(&fs::read(&prepared.executable)?)?;
        prepared.signature = checked(powershell(r#"
            $ErrorActionPreference = 'Stop'
            Import-Module (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1')
            $signature = Get-AuthenticodeSignature -LiteralPath $env:OPENUSBIO_SIGNED_ASSET
            '{0} {1}' -f $signature.Status, $signature.SignerCertificate.Subject
        "#).env("OPENUSBIO_SIGNED_ASSET", &prepared.executable))
            .unwrap_or_else(|_| "Windows signature status unavailable".to_owned());
    }
    if fs::read(&local).ok().as_deref() != Some(&download_bytes) {
        crate::proxy::write_staged(&local, &download_bytes)?;
    }
    Ok(prepared)
}

fn runtime_dll(prepared: &Prepared, architecture: crate::Architecture) -> PathBuf {
    let folder = match architecture {
        crate::Architecture::X64 => "amd64",
        crate::Architecture::X86 => "x86",
    };
    prepared
        .workspace
        .join("libusbK-3.1.0.0-bin")
        .join("bin")
        .join("dll")
        .join(folder)
        .join("libusbK.dll")
}

pub fn cached_runtime(arch: crate::Architecture) -> io::Result<Option<Vec<u8>>> {
    if !Package::LibusbK.local_path()?.is_file() {
        return Ok(None);
    }
    let prepared = prepare(Package::LibusbK, None)?;
    fs::read(runtime_dll(&prepared, arch)).map(Some)
}

pub fn run_installer(prepared: Prepared) -> io::Result<()> {
    if crate::proxy::hash(&fs::read(&prepared.executable)?)? != prepared.sha256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The installer SHA-256 has changed.",
        ));
    }
    checked(
        powershell(
            r#"
        $ErrorActionPreference = 'Stop'
        $info = [Diagnostics.ProcessStartInfo]::new($env:OPENUSBIO_INSTALLER)
        $info.WorkingDirectory = [IO.Path]::GetDirectoryName($env:OPENUSBIO_INSTALLER)
        $info.UseShellExecute = $true
        $info.Verb = 'runas'
        $result = [Diagnostics.Process]::Start($info)
        $result.WaitForExit()
        exit $result.ExitCode
    "#,
        )
        .env("OPENUSBIO_INSTALLER", &prepared.executable),
    )?;
    Ok(())
}
