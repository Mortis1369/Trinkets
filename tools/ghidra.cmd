@echo off
rem Launch Ghidra (GUI) or headless with the right JDK, without needing a global JAVA_HOME.
rem   tools\ghidra.cmd                -> GUI
rem   tools\ghidra.cmd headless ...   -> analyzeHeadless with remaining args
setlocal
set "JAVA_HOME=C:\Program Files\Eclipse Adoptium\jdk-25.0.5.10002-hotspot"
set "PATH=%JAVA_HOME%\bin;%PATH%"
set "GHIDRA=D:\ghidra\ghidra_12.3_DEV"
if /I "%~1"=="headless" (
  shift
  call "%GHIDRA%\support\analyzeHeadless.bat" %1 %2 %3 %4 %5 %6 %7 %8 %9
) else (
  call "%GHIDRA%\ghidraRun.bat"
)
endlocal
