nanobench_lib = library(
    'nanobench',
    ['./nanobench/nanobench.cpp'],
    version : '4.3.11',
    cpp_args : cpp_args
)


benchmark(
    'AllBenchmarks',
    executable(
        'benchmarks',
        ['benchmarks.cpp'],
        include_directories : shared_library_include_files,
        link_with : [nanobench_lib, shared_lib],
        cpp_args : cpp_args
    ),
)

