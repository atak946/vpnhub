# OpenVPN 3 core wrapper for VPN Hub.
#   macOS:   static library libvpnhub_ovpn.a (C API in src/ovpnglue.h), linked into the network
#            extension. Dependencies: scripts/build-deps-macos.sh (via scripts/build-macos.sh).
#   Windows: vpnhub-ovpn.exe (src/win_main.cpp), run by the VPN Hub service. Built with MSYS2
#            UCRT64 (OpenSSL and lz4 from pacman): scripts/build-windows.sh.
cmake_minimum_required(VERSION 3.20)
project(vpnhub_ovpn CXX C)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(OVPN_BUILD "${CMAKE_CURRENT_SOURCE_DIR}/build" CACHE PATH "Dependency build directory")
set(OPENVPN3_DIR "${OVPN_BUILD}/src/openvpn3" CACHE PATH "OpenVPN 3 core sources")
set(DEPS_PREFIX "" CACHE PATH "Prefix with asio, fmt, xxhash headers (and OpenSSL, lz4 on macOS)")

if (NOT EXISTS "${OPENVPN3_DIR}/client/ovpncli.cpp")
    message(FATAL_ERROR "OpenVPN 3 sources not found in ${OPENVPN3_DIR}: run the build script in scripts/")
endif ()

set(CORE_SOURCES src/ovpnglue.cpp "${OPENVPN3_DIR}/openvpn/crypto/data_epoch.cpp")
set(CORE_DEFINES ASIO_STANDALONE USE_ASIO USE_OPENSSL HAVE_LZ4 FMT_HEADER_ONLY)

if (WIN32)
    add_executable(vpnhub-ovpn src/win_main.cpp ${CORE_SOURCES})
    set(TARGET vpnhub-ovpn)
    find_package(OpenSSL REQUIRED)
    find_library(LZ4_LIB NAMES lz4 REQUIRED)
    target_compile_definitions(${TARGET} PRIVATE ${CORE_DEFINES}
        _WIN32_WINNT=0x0A00 WIN32_LEAN_AND_MEAN NOMINMAX ASIO_DISABLE_LOCAL_SOCKETS _CRT_SECURE_NO_WARNINGS)
    target_link_libraries(${TARGET} PRIVATE OpenSSL::SSL OpenSSL::Crypto ${LZ4_LIB}
        iphlpapi ws2_32 wsock32 fwpuclnt wininet setupapi rpcrt4 wtsapi32 winmm crypt32 bcrypt ole32 shell32 advapi32)
    if (MINGW)
        # Runtime DLLs (libstdc++, OpenSSL, lz4) are copied next to the exe by the build script
        target_compile_options(${TARGET} PRIVATE -Wa,-mbig-obj -Wall -Wno-unused-parameter)
    endif ()
else ()
    add_library(vpnhub_ovpn STATIC ${CORE_SOURCES})
    set(TARGET vpnhub_ovpn)
    target_compile_definitions(${TARGET} PRIVATE ${CORE_DEFINES} USE_TUN_BUILDER)
    target_compile_options(${TARGET} PRIVATE -Wall -Wno-unused-parameter -fvisibility=hidden)
    set_target_properties(${TARGET} PROPERTIES POSITION_INDEPENDENT_CODE ON)
endif ()

target_include_directories(${TARGET} PRIVATE "${OPENVPN3_DIR}" "${DEPS_PREFIX}/include" src)
