cmake_minimum_required(VERSION 3.20)
project(calc C)

enable_testing()

add_library(calc src/calc.c)
target_include_directories(calc PUBLIC src)

add_executable(test_twice tests/test_twice.c)
target_link_libraries(test_twice PRIVATE calc)
add_test(NAME twice COMMAND test_twice)

add_executable(test_add tests/test_add.c)
target_link_libraries(test_add PRIVATE calc)
add_test(NAME add COMMAND test_add)
