/*
 * Uses the elf skirt cloth from C, linked statically (libelf_cloth.a / elf_cloth.lib).
 *
 *   ./cloth_demo path/to/skirt_rig.json
 *
 * Simulates a character that stands still, runs forward at 3 m/s and stops, and prints how far
 * the hem trails behind the hips. A real host would build `targets` every frame from its hips
 * bone (targets = hips_world * hips_inverse_bind * rest) and drive its skirt bones with the
 * returned positions, like frontend/js/skirt.js does.
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "elf_cloth.h"

static char *read_file(const char *path) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    char *buf = malloc((size_t)n + 1);
    if (buf && fread(buf, 1, (size_t)n, f) != (size_t)n) { free(buf); buf = NULL; }
    if (buf) buf[n] = '\0';
    fclose(f);
    return buf;
}

#define CHECK(call)                                                                  \
    do {                                                                             \
        int32_t rc_ = (call);                                                        \
        if (rc_ < 0) {                                                               \
            fprintf(stderr, "%s failed (%d): %s\n", #call, rc_, elf_cloth_last_error()); \
            return 1;                                                                \
        }                                                                            \
    } while (0)

/* average z offset of the hem (last ring) relative to the pinned ring */
static float hem_trail(const float *p, size_t chains, size_t rings) {
    float sum = 0;
    for (size_t c = 0; c < chains; c++)
        sum += p[3 * (c * rings + rings - 1) + 2] - p[3 * (c * rings) + 2];
    return sum / (float)chains;
}

int main(int argc, char **argv) {
    const char *rig_path = argc > 1 ? argv[1] : "skirt_rig.json";
    char *rig_json = read_file(rig_path);
    if (!rig_json) { fprintf(stderr, "cannot read %s\n", rig_path); return 1; }

    printf("elf_cloth %s\n", elf_cloth_version());
    ElfCloth *cloth = elf_cloth_new(rig_json);
    free(rig_json);
    if (!cloth) { fprintf(stderr, "elf_cloth_new: %s\n", elf_cloth_last_error()); return 1; }

    const size_t n = elf_cloth_particle_count(cloth);
    const size_t chains = elf_cloth_chains(cloth), rings = elf_cloth_rings(cloth);
    float *rest = malloc(n * 3 * sizeof(float));
    float *targets = malloc(n * 3 * sizeof(float));
    float *pos = malloc(n * 3 * sizeof(float));
    if (elf_cloth_rest_positions(cloth, rest, n * 3) != n * 3) { fprintf(stderr, "rig has no rest positions\n"); return 1; }
    printf("cloth: %zu chains x %zu rings = %zu particles\n", chains, rings, n);

    ElfClothConfig cfg = elf_cloth_default_config();
    cfg.bend_hz = 6.0f;
    CHECK(elf_cloth_set_config(cloth, &cfg));

    /* two leg capsules (thighs), in the character's rest pose */
    float capsules[2 * 7] = {
         0.08f, 0.86f, 0.03f,   0.099f, 0.541f, 0.085f,   0.075f,
        -0.08f, 0.86f, 0.03f,  -0.099f, 0.541f, 0.085f,   0.075f,
    };

    const float dt = 1.0f / 60.0f;
    float z = 0.0f;
    for (int frame = 0; frame < 7 * 60; frame++) {
        const float t = frame * dt;
        const float speed = (t >= 2.0f && t < 4.0f) ? 3.0f : 0.0f; /* run between 2 s and 4 s */
        z += speed * dt;
        /* hips matrix: here just a translation along z (column-major 4x4) */
        const float pin[16] = {1, 0, 0, 0,  0, 1, 0, 0,  0, 0, 1, 0,  0, 0, z, 1};
        float caps[14];
        for (int k = 0; k < 14; k++) caps[k] = capsules[k] + ((k % 7 == 2 || k % 7 == 5) ? z : 0.0f);

        CHECK(elf_cloth_push_pose_matrix(cloth, pin, caps, 14));
        int32_t fresh = elf_cloth_step(cloth, dt);
        CHECK(fresh);
        if (fresh && frame % 60 == 59) {
            elf_cloth_positions(cloth, pos, n * 3);
            for (size_t i = 0; i < n * 3; i++)
                if (!isfinite(pos[i])) { fprintf(stderr, "non-finite position\n"); return 1; }
            printf("t=%.0fs  %-8s hips z=%5.2f  hem trails %+.3f m\n", t + dt,
                   speed > 0 ? "running" : "standing", z, hem_trail(pos, chains, rings));
        }
    }

    /* the explicit form (one x,y,z target per particle) also exists */
    for (size_t i = 0; i < n * 3; i++) targets[i] = rest[i] + (i % 3 == 2 ? z : 0.0f);
    CHECK(elf_cloth_push_pose(cloth, targets, n * 3, NULL, 0));

    /* errors are reported, never crash */
    if (elf_cloth_push_pose(cloth, targets, 5, NULL, 0) != ELF_CLOTH_STATUS_INVALID_ARGUMENT) return 1;
    printf("bad call reported: %s\n", elf_cloth_last_error());

    printf("frames simulated: %llu\n", (unsigned long long)elf_cloth_frame(cloth));
    elf_cloth_free(cloth);
    free(rest); free(targets); free(pos);
    return 0;
}
