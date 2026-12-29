@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "NOW=%TIME: =0%"
for /f "tokens=1-3 delims=:,." %%a in ("%NOW%") do set /a "NOW=(1%%a-100)*3600+(1%%b-100)*60+1%%c-100"

rem Three small helpers: this file starts itself with one of these words.
rem ask: which rooms are free? One small question to our server and its answer, a few lines of text; three tries.
if "%~1"=="ask" (
    powershell -NoProfile -Command "$q = [Text.Encoding]::ASCII.GetBytes('taclang-rooms-1'.PadRight(512, '.')); $u = New-Object Net.Sockets.UdpClient('%ADDRESS%', 8460); $u.Client.ReceiveTimeout = 2000; $from = New-Object Net.IPEndPoint([Net.IPAddress]::Any, 0); foreach ($i in 1..3) { try { [void]$u.Send($q, $q.Length); [Text.Encoding]::ASCII.GetString($u.Receive([ref]$from)); break } catch { } }" >"%ASK%\rooms.txt" 2>nul
    exit /b
)
rem pick MAP: the free rooms in random order, those of the map first; before all the room that is kept for him
if "%~1"=="pick" (
    setlocal EnableDelayedExpansion
    for /f "usebackq tokens=1-3*" %%a in ("%ASK%\rooms.txt") do (
        if defined BACK if "%%a %%b"=="kept %BACK%" if not exist "%ASK%\%BACK%.refused" echo / %BACK% %BACK_MAP% %BACK_NAME%
        if "%%c"=="free" if not exist "%ASK%\%%a.refused" (
            set "KEY=!RANDOM!"
            if defined TACLANG_ORDER set "KEY=%%a"
            if "%~2"=="3" (echo 0!KEY! %%a %%b %%d) else if "%%b"=="%~2" (echo 0!KEY! %%a %%b %%d) else echo 1!KEY! %%a %%b %%d
        )
    )
    exit /b
)
rem last PORT MAP NAME: remembers the room, for a player whose connection broke
if "%~1"=="last" (
    >"%TEMP%\taclang_last.txt" echo %2 %NOW% %3 %4 %5
    exit /b
)

title Taclang AI - Beyond All Reason
rem A private hobby project, not part of the Beyond All Reason team. This file downloads the game build and the two maps
rem with BAR's own downloader if you lack them, and starts your own BAR. It installs and changes nothing else.
set "ADDRESS=82.165.61.252"
set "ENGINE=recoil_2026.09.03"
set "GAME=Beyond All Reason test-32368-452d1d6"
set "BAR=%LOCALAPPDATA%\Programs\Beyond-All-Reason\data"
if defined BAR_DATA set "BAR=%BAR_DATA%"
if not defined BAR_PROGRAM set "BAR_PROGRAM=spring.exe"
set "WAIT=pause"
if defined TACLANG_NO_PAUSE set "WAIT=rem"
set "E=%BAR%\engine\%ENGINE%"
set "ASK=%TEMP%\taclang_ask_%RANDOM%"

echo.
echo   One against one against the Taclang AI, in your normal Beyond All Reason.
echo   Speed 1, no pausing.
echo   The replay is kept to improve the AI. If you don't want that, please close this window.
echo.
if not exist "%BAR%\engine" (
    echo   Beyond All Reason was not found in "%BAR%".
    echo   Please install it and start it once. If it lies elsewhere: set BAR_DATA to its "data" folder.
    %WAIT%
    exit /b 1
)
if not exist "%E%\%BAR_PROGRAM%" (
    echo   Your BAR does not have the engine %ENGINE%. Please start BAR once, so that it updates itself.
    echo   If this stays so, BAR has moved on and our server not yet: please try again in a day or two.
    %WAIT%
    exit /b 1
)
mkdir "%ASK%"

rem Which room? The one he was in less than 3 minutes ago, if the server keeps it for him, or a map.
set "BACK="
set "AGE=999"
if exist "%TEMP%\taclang_last.txt" for /f "usebackq tokens=1-3*" %%a in ("%TEMP%\taclang_last.txt") do (
    set /a "AGE=(NOW-%%b+86400) %% 86400"
    set "BACK=%%a"
    set "BACK_MAP=%%c"
    set "BACK_NAME=%%d"
)
if %AGE% GTR 180 set "BACK="
if defined BACK cmd /c ""%~f0" ask"
if defined BACK findstr /B /C:"kept %BACK%" "%ASK%\rooms.txt" >nul || set "BACK="
if defined BACK echo   Your match in room %BACK%, %BACK_NAME%, is still running.
if defined BACK if not defined TACLANG_BACK set /p "TACLANG_BACK=  Go back to it? Enter = yes, n = no: "
if /i "%TACLANG_BACK%"=="n" set "BACK="
if defined BACK set "TACLANG_MAP=%BACK_MAP%"
if not defined TACLANG_MAP set /p "TACLANG_MAP=  Which map? 1 = Red Comet, 2 = Pinch Point, 3 = whichever is free. Enter = 3: "
if not "%TACLANG_MAP%"=="1" if not "%TACLANG_MAP%"=="2" set "TACLANG_MAP=3"

set "PRD_RAPID_USE_STREAMER=false"
set "PRD_RAPID_REPO_MASTER=https://repos-cdn.beyondallreason.dev/repos.gz"
set "PRD_HTTP_SEARCH_URL=https://files-cdn.beyondallreason.dev/find"
set "LOST=The game build or a map could not be downloaded. Please check your internet connection and try again."
if not defined BACK echo   Looking for the game build and the maps (the first time this takes a few minutes) ...
if not defined BACK "%E%\pr-downloader.exe" --filesystem-writepath "%BAR%" --download-game "%GAME%" >nul 2>&1 || (
    echo   %LOST%
    %WAIT%
    exit /b 1
)
rem a map that is there is not fetched again: the downloader would load all of it anew
if not defined BACK if not exist "%BAR%\maps\red_comet_remake_1.8.sd7" "%E%\pr-downloader.exe" --filesystem-writepath "%BAR%" --download-map "Red Comet Remake 1.8" >nul 2>&1 || (
    echo   %LOST%
    %WAIT%
    exit /b 1
)
if not defined BACK if not exist "%BAR%\maps\pinch_point_1.03.sd7" "%E%\pr-downloader.exe" --filesystem-writepath "%BAR%" --download-map "Pinch Point 1.03" >nul 2>&1 || (
    echo   %LOST%
    %WAIT%
    exit /b 1
)

rem The server gives a seat back only after 15 seconds of silence.
set /a "REST=21-AGE"
if defined BACK if %AGE% LSS 20 (
    echo   The server still holds your old connection. Waiting %REST% seconds ...
    ping -n %REST% 127.0.0.1 >nul
)

for /L %%i in (1,1,9999) do (
    echo   Looking for a free room ...
    cmd /c ""%~f0" ask"
    cmd /c ""%~f0" pick %TACLANG_MAP%" | sort >"%ASK%\order.txt"
    if exist "%ASK%\tried" del "%ASK%\tried"
    findstr /B /C:"build 2026.09.03 06fe12715583" "%ASK%\rooms.txt" >nul && for /f "usebackq tokens=2,3*" %%p in ("%ASK%\order.txt") do if not exist "%ASK%\tried" (
        echo x>"%ASK%\tried"
        if not "%TACLANG_MAP%"=="3" if not "%%q"=="%TACLANG_MAP%" echo   No room is free on your map. Taking one on the other map.
        echo   Joining room %%p, %%r. BAR starts now; the AI loads at the same time.
        "%E%\%BAR_PROGRAM%" --isolation --write-dir "%BAR%" "spring://Guest:taclang_open@%ADDRESS%:%%p" >nul 2>&1
        rem refused? Only if the log has no line of a running game: those begin with the game's frame, [f=0...
        if exist "%ASK%\refused" del "%ASK%\refused"
        findstr /C:"Connection rejected:" /C:"Kicked from the battle" "%BAR%\infolog.txt" >nul && echo x>"%ASK%\refused"
        findstr /L /C:"[f=0" "%BAR%\infolog.txt" >nul && if exist "%ASK%\refused" del "%ASK%\refused"
        if exist "%ASK%\refused" (
            echo x>"%ASK%\%%p.refused"
            findstr /C:"fault on our side" "%BAR%\infolog.txt" >nul && (
                echo   Room %%p has a fault on our side. Looking for another one.
            ) || echo   Somebody else was faster in room %%p. Looking for another one.
        ) else (
            cmd /c ""%~f0" last %%p %%q %%r"
            rmdir /s /q "%ASK%"
            echo.
            echo   Thank you for playing. If your connection broke: start this file again within 3 minutes.
            echo   Your seat is kept for you.
            %WAIT%
            exit /b 0
        )
    )
    if not exist "%ASK%\tried" (
        findstr /B /C:"taclang-rooms-1" "%ASK%\rooms.txt" >nul && (
            echo x>"%ASK%\heard"
            findstr /B /C:"build 2026.09.03 06fe12715583" "%ASK%\rooms.txt" >nul && (
                echo   All server slots are busy. Please try again later.
                echo   Trying again every few seconds does not help: a room opens when a game ends.
            ) || echo   The server plays another build of BAR now. Please download this file again.
        ) || if exist "%ASK%\heard" (
            echo   You have probably tried too often in a short time: the server ignores you for 1 minute.
            echo   Please wait 1 minute before you try again. If it is silent then too, it is switched off or not reachable.
        ) else (
            echo   The server does not answer. Either it is switched off or not reachable, or you have tried too often
            echo   in a short time: then it ignores you for 1 minute. Please wait 1 minute before you try again.
        )
        if exist "%ASK%\*.refused" del "%ASK%\*.refused"
        ping -n 6 127.0.0.1 >nul
        echo   Press a key to try again, or close this window.
        pause >nul
    )
)
