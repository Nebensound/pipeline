cmake_minimum_required(VERSION 3.20)
project(limit CXX)

enable_testing()

add_link_options(-Wl,--build-id=0x0123456789abcdef)

add_library(limit src/limit.cpp)
target_include_directories(limit PUBLIC src)

add_executable(test_clamp tests/test_clamp.cpp)
target_link_libraries(test_clamp PRIVATE limit)
add_test(NAME clamp COMMAND test_clamp)

add_executable(test_twice tests/test_twice.cpp)
target_link_libraries(test_twice PRIVATE limit)
add_test(NAME twice COMMAND test_twice)
