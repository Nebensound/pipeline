cmake_minimum_required(VERSION 3.20)
project(table CXX)

enable_testing()

add_library(table src/table.cpp)
target_include_directories(table PUBLIC src)
target_compile_features(table PUBLIC cxx_std_17)

add_executable(test_table tests/test_table.cpp)
target_link_libraries(test_table PRIVATE table)
add_test(NAME table COMMAND test_table)
