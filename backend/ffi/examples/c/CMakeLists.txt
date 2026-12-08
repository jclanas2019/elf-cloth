# Example: link the elf cloth static library into a C program.
#
#   cmake -S . -B build -DELF_CLOTH_DIR=<path to dist/<target>>   (created by build_libs.sh/.bat)
#   cmake --build build --config Release
#   ./build/cloth_demo <path>/skirt_rig.json
cmake_minimum_required(VERSION 3.16)
project(cloth_demo C)

set(ELF_CLOTH_DIR "${CMAKE_CURRENT_LIST_DIR}/../../../../dist/host" CACHE PATH "dist/<target> folder")

add_library(elf_cloth STATIC IMPORTED)
if(MSVC)
  set_target_properties(elf_cloth PROPERTIES IMPORTED_LOCATION "${ELF_CLOTH_DIR}/lib/elf_cloth.lib")
else()
  set_target_properties(elf_cloth PROPERTIES IMPORTED_LOCATION "${ELF_CLOTH_DIR}/lib/libelf_cloth.a")
endif()
target_include_directories(elf_cloth INTERFACE "${ELF_CLOTH_DIR}/include")

# System libraries the Rust standard library needs (printed by rustc, see native-static-libs.txt)
file(READ "${ELF_CLOTH_DIR}/native-static-libs.txt" NATIVE_LIBS)
string(STRIP "${NATIVE_LIBS}" NATIVE_LIBS)
separate_arguments(NATIVE_LIBS)
target_link_libraries(elf_cloth INTERFACE ${NATIVE_LIBS})

add_executable(cloth_demo main.c)
target_link_libraries(cloth_demo PRIVATE elf_cloth)
if(NOT MSVC)
  target_link_libraries(cloth_demo PRIVATE m)
endif()
