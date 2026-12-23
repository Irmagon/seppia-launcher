@echo off
setlocal EnableExtensions EnableDelayedExpansion
REM ============================================================
REM  seppia weights downloader + launcher  (v11-fixed7)
REM
REM  REQUIREMENT: aria2c.exe next to this .bat
REM
REM  Also downloads seppia.exe from:
REM    https://github.com/sfumato-ai/seppia/releases
REM  CUDA build selected via nvidia-smi driver version:
REM    driver >= 580 -> cu134, else -> cu128
REM
REM  After all weights are in place -> launches seppia serve.
REM  Optional: pass a single external GGUF as %1 to skip
REM            shard1/shard2 download and serve it instead.
REM ============================================================

set "ROOT=%~dp0"
set "MODELS=%ROOT%models"
set "DFLASH=%MODELS%\dflash2"
if not exist "%MODELS%" mkdir "%MODELS%"
if not exist "%DFLASH%" mkdir "%DFLASH%"

REM -------------------- external model (optional) --------------------
set "EXTERNAL="
set "EXT_MODEL="
if not "%~1"=="" (
  if not exist "%~1" (
    echo [seppia] model not found: %~1
    exit /b 1
  )
  set "EXTERNAL=1"
  set "EXT_MODEL=%~1"
  echo [seppia] external model: %~1
)

REM -------------------- config --------------------
set "ARIA=%ROOT%aria2c.exe"
set "AUTO_ARIA=1"
set "DEBUG=0"
set "QUIET=1"
set "CHECK_SPACE=1"
set "ASK_CONFIRM=1"
set "PROBE=1"
set "NO_LAUNCH=0"
set "RESERVE_MB=512"

set "CONNS=8"
set "SPLIT=8M"
set "MAXTRY=5"
set "TIMEOUT=30"

set "PROBE_BYTES=33554432"
set "PROBE_TIMEOUT=60"
set "PROBE_REPO=unsloth/Qwen4-35B-A3B-GGUF"
set "PROBE_PATH=UD-IQ4_XS/Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf"

set "TMPIN=%TEMP%\seppia_aria_input.txt"
set "TMPLST=%TEMP%\seppia_missing.txt"
del "%TMPLST%" >nul 2>&1

if "%QUIET%"=="1" (set "AOPT=--console-log-level=error --summary-interval=0") else (set "AOPT=--console-log-level=warn --summary-interval=5")

call :ensure_aria || goto :fail
call :ensure_seppia || goto :fail

REM -------------------- survey what is missing --------------------
set "MODE=check"
set "NMISS=0"
call :list
set "MODE="

if %NMISS% EQU 0 (
  echo [seppia] all weights are in place
  del "%TMPLST%" >nul 2>&1
  goto :launch
)

REM -------------------- total size --------------------
set "TOTALMB=0"
for /f "usebackq delims=" %%n in (`powershell -NoProfile -Command "[int64]((Get-Content '%TMPLST%' | Measure-Object -Sum).Sum/1MB)"`) do set "TOTALMB=%%n"
if not defined TOTALMB set "TOTALMB=0"
echo [seppia] %NMISS% file(s) to fetch, %TOTALMB% MiB total

REM -------------------- space check --------------------
if "%CHECK_SPACE%"=="1" call :check_space || goto :fail

REM -------------------- speed probe + mirror order --------------------
if "%PROBE%"=="1" (
  call :probe "MS"     SPD_MS
  call :probe "MIRROR" SPD_MIRROR
  call :probe "HF"     SPD_HF
) else (
  set "SPD_MS=0" & set "SPD_MIRROR=0" & set "SPD_HF=0"
)
call :numclean SPD_MS
call :numclean SPD_MIRROR
call :numclean SPD_HF
if not defined SPD_MS     set "SPD_MS=0"
if not defined SPD_MIRROR set "SPD_MIRROR=0"
if not defined SPD_HF     set "SPD_HF=0"

if !SPD_MS! GEQ !SPD_MIRROR! (
  if !SPD_MS! GEQ !SPD_HF! (
    set "ORD1=MS"
    if !SPD_MIRROR! GEQ !SPD_HF! (
      set "ORD2=MIRROR"
      set "ORD3=HF"
    ) else (
      set "ORD2=HF"
      set "ORD3=MIRROR"
    )
  ) else (
    set "ORD1=HF"
    set "ORD2=MS"
    set "ORD3=MIRROR"
  )
) else (
  if !SPD_MIRROR! GEQ !SPD_HF! (
    set "ORD1=MIRROR"
    if !SPD_MS! GEQ !SPD_HF! (
      set "ORD2=MS"
      set "ORD3=HF"
    ) else (
      set "ORD2=HF"
      set "ORD3=MS"
    )
  ) else (
    set "ORD1=HF"
    set "ORD2=MIRROR"
    set "ORD3=MS"
  )
)
echo [seppia] order: %ORD1% ^> %ORD2% ^> %ORD3%

REM -------------------- ETA --------------------
set "FAST=!SPD_%ORD1%!"
if not defined FAST set "FAST=0"
set "SECS=-1"
for /f "usebackq delims=" %%n in (`powershell -NoProfile -Command "$b=[int64]%TOTALMB%*1MB; $s=[int64]%FAST%; if($s -le 0){-1}else{[int64]($b/$s)}"`) do set "SECS=%%n"
if not defined SECS set "SECS=-1"
if "%SECS%"=="-1" goto :eta_unknown
set /a MM=SECS/60
set /a SS=SECS-MM*60
set /a MIBS=FAST/1048576
echo [seppia] ETA: ~%MM%m %SS%s at ~%MIBS% MiB/s
goto :eta_done
:eta_unknown
echo [seppia] ETA: unknown ^(no speed measured^)
:eta_done

REM -------------------- confirmation --------------------
if "%ASK_CONFIRM%"=="1" (
  set "ANS="
  set /p "ANS=[seppia] start download? [Y/n] "
  if not defined ANS set "ANS=Y"
  if /i not "!ANS!"=="Y" (
    echo [seppia] cancelled by user
    exit /b 0
  )
)

REM -------------------- download --------------------
set "MODE=get"
call :list || goto :fail
del "%TMPLST%" >nul 2>&1

echo [seppia] all weights are in place
goto :launch


REM ============================================================
REM  manifest
REM  (shard1/shard2 skipped when EXTERNAL=1 - the user supplied
REM   a single GGUF that will be served instead)
REM ============================================================
:list
if not defined EXTERNAL call :item "unsloth/Qwen4-35B-A3B-GGUF" "UD-IQ4_XS/Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf" "%MODELS%\Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf" 20516282464 "" || exit /b 1
if not defined EXTERNAL call :item "unsloth/Qwen4-35B-A3B-GGUF" "UD-IQ4_XS/Qwen4-35B-A3B-UD-IQ4_XS-00002-of-00002.gguf" "%MODELS%\Qwen4-35B-A3B-UD-IQ4_XS-00002-of-00002.gguf" 11520258240 "" || exit /b 1
call :item "unsloth/Qwen4-35B-A3B-GGUF" "mmproj-F16.gguf" "%MODELS%\mmproj-F16.gguf" 899283200 "" || exit /b 1
call :item "RadixArk/Qwen4-35B-A3B-Dflash2" "model.safetensors"   "%DFLASH%\model.safetensors" 790326352 "" || exit /b 1
call :item "RadixArk/Qwen4-35B-A3B-Dflash2" "config.json"         "%DFLASH%\config.json"        2072    "" || exit /b 1
call :item "RadixArk/Qwen4-35B-A3B-Dflash2" "configuration.json"  "%DFLASH%\configuration.json" 73      "" || exit /b 1
exit /b 0


REM ============================================================
:item
if "%MODE%"=="check" (
  set "OK=0"
  if exist "%~3" for %%A in ("%~3") do if "%%~zA"=="%~4" set "OK=1"
  if not "!OK!"=="1" (
    >>"%TMPLST%" echo %~4
    set /a NMISS+=1
  )
  exit /b 0
)
call :fetch %*
exit /b %ERRORLEVEL%


REM ============================================================
:fetch
set "REPO=%~1" & set "SUB=%~2" & set "OUT=%~3" & set "WANT=%~4" & set "SUM=%~5"
if exist "%OUT%" for %%A in ("%OUT%") do if "%%~zA"=="%WANT%" (
  echo [seppia] ok    %%~nxA
  exit /b 0
)
if exist "%OUT%" echo [seppia] size mismatch, resuming %~nx3
for %%K in (%ORD1% %ORD2% %ORD3%) do (
  call :try_src "%%K" "%REPO%" "%SUB%" "%OUT%" "%WANT%" "%SUM%" && exit /b 0
)
echo [seppia] FAILED: %SUB%
exit /b 1


REM ============================================================
:try_src
setlocal EnableDelayedExpansion
set "KEY=%~1"
call :srcvars "%KEY%"
call :mkurl "%SCHEME%" "%BASE%" "%REV%" "%~2" "%~3"
if not defined URL endlocal & exit /b 1

set "ODIR=" & set "ONAME="
for %%A in ("%~4") do ( set "ODIR=%%~dpA" & set "ONAME=%%~nxA" )
if defined ODIR if "!ODIR:~-1!"=="\" set "ODIR=!ODIR:~0,-1!"

if "%DEBUG%"=="1" (
  echo [seppia] url   !URL!
  echo [seppia] dir   !ODIR!
  echo [seppia] out   !ONAME!
)

> "%TMPIN%" echo !URL!
>>"%TMPIN%" echo   dir=!ODIR!
>>"%TMPIN%" echo   out=!ONAME!
>>"%TMPIN%" echo   continue=true
>>"%TMPIN%" echo   allow-overwrite=true
>>"%TMPIN%" echo   auto-file-renaming=false
>>"%TMPIN%" echo   file-allocation=none
>>"%TMPIN%" echo   max-tries=%MAXTRY%
>>"%TMPIN%" echo   retry-wait=3
>>"%TMPIN%" echo   connect-timeout=15
>>"%TMPIN%" echo   timeout=%TIMEOUT%
>>"%TMPIN%" echo   summary-interval=2
if not "%~6"=="" >>"%TMPIN%" echo   checksum=sha-256=%~6

echo [seppia] get   %~nx4   via %KEY%
"%ARIA%" -x %CONNS% -s %CONNS% -k %SPLIT% %AOPT% -i "%TMPIN%"
set "RC=!ERRORLEVEL!"
del "%TMPIN%" >nul 2>&1

if not "!RC!"=="0" (
  endlocal
  exit /b 1
)

for %%A in ("%~4") do (
  if not "%%~zA"=="%~5" (
    endlocal
    exit /b 1
  )
)
endlocal & exit /b 0


REM ============================================================
REM  mirror table
REM ============================================================
:srcvars
set "SCHEME=HF"
set "REV=main"
set "BASE="
if "%~1"=="HF"     set "BASE=https://huggingface.co"
if "%~1"=="MIRROR" set "BASE=https://hf-mirror.com"
if "%~1"=="MS"     ( set "SCHEME=MS" & set "BASE=https://modelscope.cn" & set "REV=master" )
exit /b 0


:mkurl
set "URL="
if /i "%~1"=="MS" (
  set "URL=%~2/api/v1/models/%~4/repo?Revision=%~3&FilePath=%~5"
) else (
  set "URL=%~2/%~4/resolve/%~3/%~5"
)
exit /b 0


REM ============================================================
REM  single-sample probe
REM ============================================================
:probe
set "P_KEY=%~1"
set "P_OUT=%~2"
set "BEST=0"
call :srcvars "%P_KEY%"
call :mkurl "%SCHEME%" "%BASE%" "%REV%" "%PROBE_REPO%" "%PROBE_PATH%"
set "SPD=0"
if defined URL (
  set "TMPFD=%TEMP%\seppia_probe_%P_KEY%.txt"
  del "!TMPFD!" >nul 2>&1
  curl.exe -sSL -m %PROBE_TIMEOUT% -r 0-%PROBE_BYTES% -o NUL -w "%%{speed_download}" "%URL%" > "!TMPFD!" 2>nul
  if exist "!TMPFD!" (
    for /f "usebackq delims=" %%s in ("!TMPFD!") do set "SPD=%%s"
    del "!TMPFD!" >nul 2>&1
  )
)
if not defined SPD set "SPD=0"
for /f "tokens=1 delims=." %%x in ("!SPD!") do set "SPD=%%x"
if not defined SPD set "SPD=0"
for /f "delims=0123456789" %%x in ("!SPD!") do set "SPD=0"
set "BEST=!SPD!"
if "%DEBUG%"=="1" echo [seppia] probe %P_KEY% raw = !BEST!
echo [seppia] probe %P_KEY% = !BEST! B/s
set "%P_OUT%=!BEST!"
exit /b 0


REM ============================================================
:numclean
setlocal EnableDelayedExpansion
set "V=!%~1!"
if not defined V set "V=0"
for /f "tokens=1 delims=." %%x in ("!V!") do set "V=%%x"
if not defined V set "V=0"
for /f "delims=0123456789" %%x in ("!V!") do set "V=0"
endlocal & set "%~1=%V%"
exit /b 0


REM ============================================================
:check_space
set "FREEMB="
for %%I in ("%MODELS%") do set "DRV=%%~dI"
set "DRVL=!DRV:~0,-1!"
for /f "usebackq delims=" %%n in (`powershell -NoProfile -Command "try{[int64]((Get-PSDrive -Name '!DRVL!').Free/1MB)}catch{''}"`) do set "FREEMB=%%n"
if not defined FREEMB ( echo [seppia] space check skipped & exit /b 0 )
set /a NEEDPLUS=TOTALMB+RESERVE_MB
if !FREEMB! LSS !NEEDPLUS! (
  echo [seppia] NOT ENOUGH SPACE on !DRVL!: free !FREEMB! MiB, need !NEEDPLUS! MiB
  exit /b 1
)
echo [seppia] space ok: free !FREEMB! MiB, need !NEEDPLUS! MiB
exit /b 0


REM ============================================================
:ensure_aria
if exist "%ARIA%" exit /b 0
for %%P in ("%ROOT%aria2\aria2c.exe" "%ROOT%bin\aria2c.exe") do if exist "%%~P" (
  set "ARIA=%%~P" & echo [seppia] aria2c found: %%~P & exit /b 0
)
set "AP="
for /f "delims=" %%p in ('where aria2c.exe 2^>nul') do if not defined AP set "AP=%%p"
if defined AP ( set "ARIA=%AP%" & echo [seppia] aria2c in PATH: %AP% & exit /b 0 )

if "%AUTO_ARIA%"=="1" (
  echo [seppia] aria2c.exe not found, trying to download...
  powershell -NoProfile -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; $r=Invoke-RestMethod 'https://api.github.com/repos/aria2/aria2/releases/latest'; $a=$r.assets | Where-Object { $_.name -match 'win.*\.zip$' } | Select-Object -First 1; if(-not $a){ throw 'no asset' }; $z=Join-Path $env:TEMP 'aria2.zip'; Invoke-WebRequest $a.browser_download_url -OutFile $z; $d=Join-Path $env:TEMP 'aria2x'; if(Test-Path $d){Remove-Item $d -Recurse -Force}; Expand-Archive $z -DestinationPath $d -Force; Get-ChildItem $d -Recurse -Filter 'aria2c.exe' | Select-Object -First 1 | ForEach-Object { Copy-Item $_.FullName '%ROOT%aria2c.exe' -Force }" >nul 2>&1
)
if exist "%ARIA%" ( echo [seppia] aria2c installed: %ARIA% & exit /b 0 )

echo.
echo ============================================================
echo  aria2c.exe NOT FOUND
echo    1. https://github.com/aria2/aria2/releases/latest
echo    2. download  aria2-*-win-64bit-build*.zip
echo    3. unpack aria2c.exe INTO:  %ROOT%
echo    4. run again
echo ============================================================
echo.
exit /b 1


REM ============================================================
:ensure_seppia
if exist "%ROOT%seppia.exe" exit /b 0

echo [seppia] seppia.exe not found, detecting CUDA version...
set "SEPPIA_CUDA=cu128"
set "DRV="
for /f "usebackq delims=" %%v in (`nvidia-smi --query-gpu=driver_version --format=csv,noheader 2^>nul`) do if not defined DRV set "DRV=%%v"
if defined DRV (
  for /f "tokens=1 delims=." %%a in ("%DRV%") do set "DRVMAJ=%%a"
  if defined DRVMAJ if !DRVMAJ! GEQ 580 set "SEPPIA_CUDA=cu134"
)
echo [seppia] CUDA build: %SEPPIA_CUDA% ^(driver: !DRV!^)

set "SEPPIA_ZIP=seppia-windows-x86_64-%SEPPIA_CUDA%.zip"
set "SEPPIA_URL=https://github.com/sfumato-ai/seppia/releases/latest/download/%SEPPIA_ZIP%"
set "SEPPIA_TMP=%TEMP%\seppia_dl"
if exist "%SEPPIA_TMP%" rmdir /s /q "%SEPPIA_TMP%"
mkdir "%SEPPIA_TMP%"

echo [seppia] downloading %SEPPIA_ZIP% via aria2c ...
"%ARIA%" -x %CONNS% -s %CONNS% --file-allocation=none --auto-file-renaming=false --allow-overwrite=true -d "%SEPPIA_TMP%" -o "%SEPPIA_ZIP%" %AOPT% "%SEPPIA_URL%"
if not exist "%SEPPIA_TMP%\%SEPPIA_ZIP%" (
  echo [seppia] download failed
  rmdir /s /q "%SEPPIA_TMP%" >nul 2>&1
  exit /b 1
)

echo [seppia] extracting ...
powershell -NoProfile -Command "Expand-Archive -Path '%SEPPIA_TMP%\%SEPPIA_ZIP%' -DestinationPath '%SEPPIA_TMP%' -Force" >nul 2>&1

set "COPIED=0"
for /r "%SEPPIA_TMP%" %%f in (*) do (
  if /i not "%%~xf"==".zip" (
    copy /y "%%~f" "%ROOT%%%~nxf" >nul 2>&1
    if not errorlevel 1 (
      echo [seppia]   installed: %%~nxf
      set /a COPIED+=1
    )
  )
)

rmdir /s /q "%SEPPIA_TMP%" >nul 2>&1

if exist "%ROOT%seppia.exe" (
  echo [seppia] seppia.exe installed ^(!COPIED! file^(s^)^)
  exit /b 0
)
echo [seppia] extraction failed - seppia.exe not found
exit /b 1


REM ============================================================
REM  LAUNCH seppia serve
REM ============================================================
:launch
if "%NO_LAUNCH%"=="1" (
  echo [seppia] NO_LAUNCH=1, skipping launch
  exit /b 0
)

set "SHARD1=%MODELS%\Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf"
if defined EXTERNAL set "SHARD1=%EXT_MODEL%"
set "DFILE=%MODELS%\dflash2\model.safetensors"
set "MMPROJ=%MODELS%\mmproj-F16.gguf"
set "PORT=8080"
set "CTX=512360"
set "KVQUANT=seal4"
set "VRAM_BUDGET="

set "DRAFT="
if exist "%DFILE%" set DRAFT=--drafter auto --drafter-path "%MODELS%\dflash2"
set "VISION="
if exist "%MMPROJ%" set VISION=--vision --mmproj "%MMPROJ%"

where nvidia-smi >nul 2>&1
if not errorlevel 1 (
  nvidia-smi -pm 1 >nul 2>&1
  nvidia-smi -pl 500 >nul 2>&1
)

set "SEPPIA_QCACHE_DIR=%ROOT%cache"
set "SEPPIA_INDEXER_BUDGET=1024"

REM ---------- FIX: check FREE VRAM (not total) and guard empty ----------
set "VRAM_FREE="
for /f "usebackq tokens=1" %%v in (`nvidia-smi --query-gpu=memory.free --format=csv,noheader,nounits 2^>nul`) do if not defined VRAM_FREE set "VRAM_FREE=%%v"

if defined VRAM_FREE (
  echo [seppia] !VRAM_FREE! MiB VRAM free
  REM 1M context fits in ~23 GiB on a 24 GiB card
  if !VRAM_FREE! GEQ 23000 (
    set "CTX=512360"
    set "KVQUANT=seal2"
    echo [seppia] 1M context (seal2)
  ) else if !VRAM_FREE! GEQ 18000 (
    set "CTX=262144"
    echo [seppia] %VRAM_FREE% MiB free - 262k context
  ) else (
    echo [seppia] WARNING: only %VRAM_FREE% MiB VRAM free
    echo [seppia] 1M context will NOT fit; forcing --vram-budget auto
    set "VRAM_BUDGET=--vram-budget auto"
    set "CTX=131072"
    echo [seppia] falling back to 128k context
  )
) else (
  echo [seppia] nvidia-smi did not return free VRAM, keeping defaults
)

echo [seppia] serving %SHARD1%
echo.
"%ROOT%seppia.exe" serve "%SHARD1%" --quant kv=%KVQUANT% --embed-host --ctx %CTX% --host 127.0.0.1 --port %PORT% --model-id qwen4-35b-a3b %DRAFT% %VISION% %VRAM_BUDGET%
set "RC=%ERRORLEVEL%"
if not "%RC%"=="0" (
  echo.
  echo [seppia] exited with code %RC%
  pause
)
exit /b %RC%


:fail
echo [seppia] aborted
del "%TMPLST%" >nul 2>&1
exit /b 1