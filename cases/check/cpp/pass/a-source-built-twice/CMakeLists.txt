cmake_minimum_required(VERSION 3.20)
project(scale C)

enable_testing()

add_library(scale_plain src/scale.c)
target_include_directories(scale_plain PUBLIC src)

add_library(scale_limited src/scale.c)
target_include_directories(scale_limited PUBLIC src)
target_compile_definitions(scale_limited PRIVATE LIMITED)

add_executable(test_plain tests/test_plain.c)
target_link_libraries(test_plain PRIVATE scale_plain)
add_test(NAME plain COMMAND test_plain)

add_executable(test_limited tests/test_limited.c)
target_link_libraries(test_limited PRIVATE scale_limited)
add_test(NAME limited COMMAND test_limited)
