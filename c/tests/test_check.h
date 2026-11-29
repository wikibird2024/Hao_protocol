#ifndef TEST_CHECK_H
#define TEST_CHECK_H

#include <stdbool.h>
#include <stdint.h>

/* Counts a check; prints the place of a failed one. */
void Test_Check(bool is_true, const char *text, const char *file, uint32_t line);
void Test_Section(const char *name);

#define CHECK(condition) Test_Check((condition), #condition, __FILE__, (uint32_t)__LINE__)

void TestVectors_Run(void);
void TestDevice_Run(void);

#endif /* TEST_CHECK_H */
