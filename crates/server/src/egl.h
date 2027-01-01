#ifndef X12_EGL_H
#define X12_EGL_H
#include "egl_formats.h"

int x12_egl_supports(EGLDisplay display, struct x12_egl_format offer);

/* Borrow the caller's validated, single-plane DMA-BUF. The caller retains
 * storage through completion and destroys the returned image on this display.
 * No CPU mapping or implicit modifier fallback. */
EGLImageKHR x12_egl_import(EGLDisplay display, struct x12_egl_format offer,
                           int width, int height, int fd, int stride, int offset);

/* Borrow a sync_file on the current context. Return 1 if already signaled,
 * 2 if pending at the pre-wait poll, or 0 on error. */
int x12_egl_queue_wait(int fd);

/* Single-shot diagnostic. NULL selects a surfaceless display. */
int x12_egl_check(const char *node);
int x12_egl_check_native(const char *node);
#endif
