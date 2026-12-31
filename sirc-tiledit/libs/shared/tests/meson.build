shared_test_source_files = [
    './catch2/catch_amalgamated.cpp'
]
test_env = ['DYLD_LIBRARY_PATH=' + join_paths(meson.global_source_root(), 'third-party/libsirc/lib/'),
            'LD_LIBRARY_PATH=' + join_paths(meson.global_source_root(), 'third-party/libsirc/lib/')]

# Tests

test(
    'TileGen',
    executable(
        'test_tilegen',
        'tilegen.test.cpp',
        shared_test_source_files,
        include_directories : shared_library_include_files,
        link_with : shared_lib,
        dependencies : dependency('libpng'),
        cpp_args : cpp_args

    ),
    env : test_env
)
