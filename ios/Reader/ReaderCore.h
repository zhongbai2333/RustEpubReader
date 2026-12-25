#ifndef READER_CORE_H
#define READER_CORE_H
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
// request: borrowed UTF-8 JSON; result: owned UTF-8 JSON, freed exactly once.
char *reader_ios_request(const char *request);
void reader_ios_free(char *result);
// Diagnostic binary transport. Copy read-only bytes before freeing the handle.
typedef struct ReaderImageBuffer ReaderImageBuffer;
ReaderImageBuffer *reader_ios_image_read(const char *request);
const uint8_t *reader_ios_image_data(const ReaderImageBuffer *buffer);
size_t reader_ios_image_length(const ReaderImageBuffer *buffer);
void reader_ios_image_free(ReaderImageBuffer *buffer);
uint64_t reader_ios_epoch(void);
void reader_ios_cancel_sync(void);
void reader_ios_stop_nearby(void);
// Borrowed UTF-8 page body. Pass zero image seconds for text-only pages.
uint64_t reader_ios_floating_delay_ms(const char *text, int32_t speed, int32_t image_seconds, bool after_manual_turn);
#endif
