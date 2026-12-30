/* Stores the native activation image without relying on Zend allocation or layout. */
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

extern unsigned char elephc_state_begin[], elephc_state_end[];
extern unsigned char elephc_state_zero_begin[], elephc_state_zero_end[];

static unsigned char *ep_template;
static size_t ep_data_size, ep_zero_size, ep_state_size;

/* Initialized and zero-filled native storage need not be adjacent in the loaded module. */
static void ep_state_save(unsigned char *image)
{
    memcpy(image, elephc_state_begin, ep_data_size);
    memcpy(image + ep_data_size, elephc_state_zero_begin, ep_zero_size);
}

static void ep_state_restore(const unsigned char *image)
{
    memcpy(elephc_state_begin, image, ep_data_size);
    memcpy(elephc_state_zero_begin, image + ep_data_size, ep_zero_size);
}

/* The initial zero region is implicit, so MINIT stores only initialized bytes. */
static void ep_state_reset(void)
{
    memcpy(elephc_state_begin, ep_template, ep_data_size);
    memset(elephc_state_zero_begin, 0, ep_zero_size);
}

/* Captures the initial bytes and checks the packed image size before publication. */
static bool ep_state_initialize(void)
{
    ep_data_size = (uintptr_t)elephc_state_end - (uintptr_t)elephc_state_begin;
    ep_zero_size = (uintptr_t)elephc_state_zero_end - (uintptr_t)elephc_state_zero_begin;
    if (ep_zero_size > SIZE_MAX - ep_data_size) { return false; }
    ep_state_size = ep_data_size + ep_zero_size;
    ep_template = malloc(ep_data_size ? ep_data_size : 1);
    if (!ep_template) { return false; }
    memcpy(ep_template, elephc_state_begin, ep_data_size);
    return true;
}

/* A fresh request owns one zero-filled image with the initialized bytes overlaid. */
static unsigned char *ep_state_new_image(void)
{
    unsigned char *image = calloc(1, ep_state_size);
    if (image) { memcpy(image, ep_template, ep_data_size); }
    return image;
}

/* Copies the complete saved state between two allocated images. */
static void ep_state_copy_image(unsigned char *destination, const unsigned char *source)
{
    memcpy(destination, source, ep_state_size);
}

/* Captures the last committed request state before a callback can park the execution. */
static unsigned char *ep_state_checkpoint(const unsigned char *image)
{
    unsigned char *checkpoint = malloc(ep_state_size ? ep_state_size : 1);
    if (checkpoint) { ep_state_copy_image(checkpoint, image); }
    return checkpoint;
}

/* Removes the visible lease before retiring a request or checkpoint image. */
static void ep_state_drop_image(unsigned char **slot)
{
    unsigned char *image = *slot;
    *slot = NULL;
    free(image);
}

/* Retires the initialized image during startup rollback or normal module shutdown. */
static void ep_state_shutdown(void)
{
    ep_state_drop_image(&ep_template);
}
