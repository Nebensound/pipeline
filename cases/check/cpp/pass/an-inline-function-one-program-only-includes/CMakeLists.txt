cmake_minimum_required(VERSION 3.20)
project(steps CXX)

enable_testing()

add_executable(test_include tests/test_include.cpp)
target_include_directories(test_include PRIVATE src)
add_test(NAME include COMMAND test_include)

add_executable(test_steps tests/test_steps.cpp)
target_include_directories(test_steps PRIVATE src)
add_test(NAME steps COMMAND test_steps)
