#pragma once
#include <stdint.h>

int32_t groova_run(const char *directory);
void groova_cancel_import(void);
void groova_control(const char *action, int64_t value);
// Blocking, off the main queue only. Destination points to at least size bytes.
int32_t groova_read_range(const char *url, uint64_t start, uint32_t size, uint8_t *destination);
