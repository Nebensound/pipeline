cmake_minimum_required(VERSION 3.20)
project(calc C)

set(CMAKE_C_FLAGS "")

enable_testing()

add_library(calc src/calc.c)
target_include_directories(calc PUBLIC src)

add_executable(test_calc tests/test_calc.c)
target_link_libraries(test_calc PRIVATE calc)
add_test(NAME calc COMMAND test_calc)
