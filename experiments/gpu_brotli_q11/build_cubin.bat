@echo off
rem Builds cuda\g2.cu into %1 (a cubin). Called by build.rs; needs MSVC for nvcc's host side.
call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat" >nul
"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5\bin\nvcc.exe" -arch=sm_120 -cubin -O3 -fmad=false -prec-div=true -prec-sqrt=true -lineinfo %G2_NVCC_FLAGS% -o %1 "%~dp0cuda\g2.cu"
