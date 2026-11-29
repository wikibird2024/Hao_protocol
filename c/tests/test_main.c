#include "test_check.h"

#include <stdio.h>

static uint32_t s_check_count;
static uint32_t s_failure_count;
static const char *s_section = "";

void Test_Section(const char *name)
{
    s_section = name;
}

void Test_Check(bool is_true, const char *text, const char *file, uint32_t line)
{
    s_check_count++;
    if (!is_true) {
        s_failure_count++;
        printf("FAIL [%s] %s:%lu: %s\n", s_section, file, (unsigned long)line, text);
    }
}

int main(void)
{
    TestVectors_Run();
    TestDevice_Run();
    printf("%lu checks, %lu failed\n", (unsigned long)s_check_count, (unsigned long)s_failure_count);
    return (s_failure_count == 0U) ? 0 : 1;
}
