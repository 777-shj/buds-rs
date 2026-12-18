@echo off
REM Build with the GNU toolchain (stable-x86_64-pc-windows-gnu).
REM
REM Why GNU: it links without the Windows SDK import libraries. If you have
REM the MSVC build tools installed, `cargo build --release` works too.
REM
REM Override CARGO_HOME / RUSTUP_HOME / MINGW_BIN via environment if your
REM toolchain lives elsewhere; the defaults below just use the standard paths.

if not defined CARGO_HOME set CARGO_HOME=%USERPROFILE%\.cargo
if not defined RUSTUP_HOME set RUSTUP_HOME=%USERPROFILE%\.rustup

REM MinGW bin (gcc / dlltool / ld). Prefer an explicit MINGW_BIN, otherwise
REM the copy bundled inside the Rust GNU toolchain.
if not defined MINGW_BIN (
    for /d %%D in ("%RUSTUP_HOME%\toolchains\stable-x86_64-pc-windows-gnu*") do (
        set "MINGW_BIN=%%~fD\lib\rustlib\x86_64-pc-windows-gnu\bin"
    )
)
if defined MINGW_BIN set "PATH=%MINGW_BIN%;%MINGW_BIN%\self-contained;%PATH%"
set "PATH=%CARGO_HOME%\bin;%PATH%"

REM Clear proxy variables that sometimes break the local toolchain downloads.
set HTTPS_PROXY=
set HTTP_PROXY=
set https_proxy=
set http_proxy=

cd /d "%~dp0"
rustup run stable-x86_64-pc-windows-gnu cargo %*
