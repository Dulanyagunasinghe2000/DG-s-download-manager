@echo off
cd /d "%~dp0"

echo Building Rust DG Download Manager workspace (Release)...
cargo build --release
if errorlevel 1 exit /b 1

echo Assembling dist_rust\DGDownloadManager_Portable...
if exist "dist_rust\DGDownloadManager_Portable" rmdir /s /q "dist_rust\DGDownloadManager_Portable"
mkdir "dist_rust\DGDownloadManager_Portable"

copy /y "target\release\DGDownloadManager.exe" "dist_rust\DGDownloadManager_Portable\" >nul
copy /y "target\release\DGDMNativeHost.exe" "dist_rust\DGDownloadManager_Portable\" >nul
if exist "bin\yt-dlp.exe" copy /y "bin\yt-dlp.exe" "dist_rust\DGDownloadManager_Portable\" >nul
if exist "bin\deno.exe" copy /y "bin\deno.exe" "dist_rust\DGDownloadManager_Portable\" >nul
if exist "bin\ffmpeg.exe" copy /y "bin\ffmpeg.exe" "dist_rust\DGDownloadManager_Portable\" >nul
xcopy /e /i /y "..\chrome_extension" "dist_rust\DGDownloadManager_Portable\chrome_extension" >nul
copy /y "..\README.md" "dist_rust\DGDownloadManager_Portable\" >nul
copy /y "..\QUICK_START.txt" "dist_rust\DGDownloadManager_Portable\" >nul

echo Packing setup_payload.zip...
if not exist "target\setup_tmp" mkdir "target\setup_tmp"
if exist "target\setup_tmp\stage" rmdir /s /q "target\setup_tmp\stage"
mkdir "target\setup_tmp\stage"
xcopy /e /i /y "dist_rust\DGDownloadManager_Portable" "target\setup_tmp\stage" >nul
copy /y "target\release\Uninstall.exe" "target\setup_tmp\stage\" >nul
if exist "target\setup_tmp\setup_payload.zip" del /q "target\setup_tmp\setup_payload.zip"

powershell -NoProfile -ExecutionPolicy Bypass -Command "Compress-Archive -Path 'target\setup_tmp\stage\*' -DestinationPath 'target\setup_tmp\setup_payload.zip' -CompressionLevel Optimal"
if errorlevel 1 exit /b 1

echo Embedding payload into DGDownloadManager_Setup.exe...
copy /y "target\release\DGDownloadManager_Setup.exe" "dist_rust\DGDownloadManager_Setup.exe" >nul
powershell -NoProfile -ExecutionPolicy Bypass -Command "$exe='dist_rust\DGDownloadManager_Setup.exe'; $zip='target\setup_tmp\setup_payload.zip'; $zb=[System.IO.File]::ReadAllBytes($zip); $fs=[System.IO.File]::Open($exe,[System.IO.FileMode]::Append); try { $fs.Write($zb,0,$zb.Length); $lb=[BitConverter]::GetBytes([uint64]$zb.LongLength); $fs.Write($lb,0,8); $mg=[System.Text.Encoding]::ASCII.GetBytes('DGDMZIP1'); $fs.Write($mg,0,8) } finally { $fs.Dispose() }"
if errorlevel 1 exit /b 1
if exist "target\setup_tmp" rmdir /s /q "target\setup_tmp"

echo Updating workspace root binaries and DGDownloadManager_Release...
copy /y "target\release\DGDownloadManager.exe" "..\" >nul
copy /y "target\release\DGDMNativeHost.exe" "..\" >nul
if exist "bin\yt-dlp.exe" copy /y "bin\yt-dlp.exe" "..\" >nul
if exist "bin\deno.exe" copy /y "bin\deno.exe" "..\" >nul
if exist "bin\ffmpeg.exe" copy /y "bin\ffmpeg.exe" "..\" >nul
copy /y "dist_rust\DGDownloadManager_Setup.exe" "..\" >nul

if exist "..\DGDownloadManager_Release" rmdir /s /q "..\DGDownloadManager_Release"
mkdir "..\DGDownloadManager_Release"
copy /y "dist_rust\DGDownloadManager_Setup.exe" "..\DGDownloadManager_Release\" >nul
copy /y "..\README.md" "..\DGDownloadManager_Release\" >nul
copy /y "..\QUICK_START.txt" "..\DGDownloadManager_Release\" >nul
xcopy /e /i /y "..\chrome_extension" "..\DGDownloadManager_Release\chrome_extension" >nul

echo Done! Rust binaries, Setup installer, and Release folder updated.
