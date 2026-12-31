#include "CBallast.h"

// SwiftPM doesn't watch the library, so its checksum is compiled in: a new
// library changes this file's object, and the app is linked again.
#if __has_include("../../rust/target/app/checksum.h")
#include "../../rust/target/app/checksum.h"
const char ballast_library_checksum[] = BALLAST_LIBRARY_CHECKSUM;
#else
#error "The Rust engine isn't built yet. Run ./scripts/build-rust.sh, then build again."
#endif
