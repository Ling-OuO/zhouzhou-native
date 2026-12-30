@echo off
setlocal
cd /d "%~dp0"
start "" "%~dp0target\release\zhouzhou-radio.exe" --port 8787 --data-dir "%~dp0preview-editor-ui" --assets-dir "%~dp0assets" --open-editor
endlocal
