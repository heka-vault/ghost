// Loaded only into the disposable ibus-x11 helper. Ubuntu's 1.5.34~rc2
// starts Xlib in the C locale, losing characters in COMPOUND_TEXT conversion.
#include <locale.h>
#include <stdlib.h>

__attribute__((constructor)) static void init_locale(void) {
	unsetenv("LD_PRELOAD");
	if (!setlocale(LC_CTYPE, "C.UTF-8")) abort();
}
