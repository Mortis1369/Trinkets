@echo off
rem Launch Ghidra (GUI) or headless with the right JDK, without needing a global JAVA_HOME.
rem   tools\ghidra.cmd                -> GUI
rem   tools\ghidra.cmd headless ...   -> analyzeHeadless with all remaining args
setlocal
set "JAVA_HOME=C:\Program Files\Eclipse Adoptium\jdk-25.0.5.10002-hotspot"
set "PATH=%JAVA_HOME%\bin;%PATH%"
set "GHIDRA=D:\ghidra\ghidra_12.3_DEV"
if /I not "%~1"=="headless" (
  call "%GHIDRA%\ghidraRun.bat"
  goto :done
)
rem Collect every argument after "headless" (cmd's %1..%9 limit does not apply
rem to shift loops). Arguments keep their original quoting.
set "ARGS="
:collect
shift
if "%~1"=="" goto :run
set ARGS=%ARGS% %1
goto :collect
:run
call "%GHIDRA%\support\analyzeHeadless.bat" %ARGS%
:done
endlocal
