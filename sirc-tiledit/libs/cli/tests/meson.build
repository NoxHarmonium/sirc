test(
    'CommandLine',
    executable(
        'test_cli',
        'cli.test.cpp',
        '../../shared/tests/catch2/catch_amalgamated.cpp',
        include_directories : [shared_library_include_files, include_directories('../../shared/tests')],
        link_with : shared_lib,
        cpp_args : cpp_args
    ),
    env : test_env + ['SIRC_TILEDIT=' + tiledit_cli.full_path()],
    depends : tiledit_cli
)
