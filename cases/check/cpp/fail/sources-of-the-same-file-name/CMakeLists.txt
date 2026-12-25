cmake_minimum_required(VERSION 3.20)
project(drivers C)

enable_testing()

add_library(drivers src/spi/driver.c src/uart/driver.c)
target_include_directories(drivers PUBLIC src)

add_executable(test_drivers tests/test_drivers.c)
target_link_libraries(test_drivers PRIVATE drivers)
add_test(NAME drivers COMMAND test_drivers)
