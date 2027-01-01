@echo off
rem Opens the server's screens in the browser. Keep this window open while you look at them.
title NextM UI
start "" http://127.0.0.1:4790
node "%~dp0serve.mjs"
if errorlevel 1 timeout /t 3 >nul
