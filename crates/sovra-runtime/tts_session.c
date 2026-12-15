/* Resident Kokoro speaker for the pinned sherpa-onnx 2.0.3 package.
   The offline-tts executable loads the model, writes one wave, and exits.
   This child dlopens that same package's C library and keeps it loaded.
   Sovra never calls the library from Rust. */

#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <dlfcn.h>
#include <unistd.h>
#endif

typedef struct SherpaOnnxOfflineTtsVitsModelConfig {
    const char *model;
    const char *lexicon;
    const char *tokens;
    const char *data_dir;
    float noise_scale;
    float noise_scale_w;
    float length_scale;
    const char *dict_dir;
} SherpaOnnxOfflineTtsVitsModelConfig;

typedef struct SherpaOnnxOfflineTtsMatchaModelConfig {
    const char *acoustic_model;
    const char *vocoder;
    const char *lexicon;
    const char *tokens;
    const char *data_dir;
    float noise_scale;
    float length_scale;
    const char *dict_dir;
} SherpaOnnxOfflineTtsMatchaModelConfig;

typedef struct SherpaOnnxOfflineTtsKokoroModelConfig {
    const char *model;
    const char *voices;
    const char *tokens;
    const char *data_dir;
    float length_scale;
    const char *dict_dir;
    const char *lexicon;
    const char *lang;
} SherpaOnnxOfflineTtsKokoroModelConfig;

typedef struct SherpaOnnxOfflineTtsKittenModelConfig {
    const char *model;
    const char *voices;
    const char *tokens;
    const char *data_dir;
    float length_scale;
    const char *lexicon;
} SherpaOnnxOfflineTtsKittenModelConfig;

typedef struct SherpaOnnxOfflineTtsZipvoiceModelConfig {
    const char *tokens;
    const char *encoder;
    const char *decoder;
    const char *vocoder;
    const char *data_dir;
    const char *lexicon;
    float feat_scale;
    float t_shift;
    float target_rms;
    float guidance_scale;
} SherpaOnnxOfflineTtsZipvoiceModelConfig;

typedef struct SherpaOnnxOfflineTtsPocketModelConfig {
    const char *lm_flow;
    const char *lm_main;
    const char *encoder;
    const char *decoder;
    const char *text_conditioner;
    const char *vocab_json;
    const char *token_scores_json;
    int32_t voice_embedding_cache_capacity;
} SherpaOnnxOfflineTtsPocketModelConfig;

typedef struct SherpaOnnxOfflineTtsSupertonicModelConfig {
    const char *duration_predictor;
    const char *text_encoder;
    const char *vector_estimator;
    const char *vocoder;
    const char *tts_json;
    const char *unicode_indexer;
    const char *voice_style;
} SherpaOnnxOfflineTtsSupertonicModelConfig;

typedef struct SherpaOnnxOfflineTtsModelConfig {
    SherpaOnnxOfflineTtsVitsModelConfig vits;
    int32_t num_threads;
    int32_t debug;
    const char *provider;
    SherpaOnnxOfflineTtsMatchaModelConfig matcha;
    SherpaOnnxOfflineTtsKokoroModelConfig kokoro;
    SherpaOnnxOfflineTtsKittenModelConfig kitten;
    SherpaOnnxOfflineTtsZipvoiceModelConfig zipvoice;
    SherpaOnnxOfflineTtsPocketModelConfig pocket;
    SherpaOnnxOfflineTtsSupertonicModelConfig supertonic;
} SherpaOnnxOfflineTtsModelConfig;

typedef struct SherpaOnnxOfflineTtsConfig {
    SherpaOnnxOfflineTtsModelConfig model;
    const char *rule_fsts;
    int32_t max_num_sentences;
    const char *rule_fars;
    float silence_scale;
} SherpaOnnxOfflineTtsConfig;

typedef struct SherpaOnnxGeneratedAudio {
    const float *samples;
    int32_t n;
    int32_t sample_rate;
} SherpaOnnxGeneratedAudio;

typedef struct SherpaOnnxOfflineTts SherpaOnnxOfflineTts;

/* LP64 / Windows x64 layout of sherpa-onnx 2.0.3 c-api.h. A mismatch means
   this helper must not be shipped; the build falls back to one-shot speech. */
_Static_assert(sizeof(SherpaOnnxOfflineTtsVitsModelConfig) == 56, "vits abi");
_Static_assert(sizeof(SherpaOnnxOfflineTtsKokoroModelConfig) == 64, "kokoro abi");
_Static_assert(sizeof(SherpaOnnxOfflineTtsModelConfig) == 424, "model abi");
_Static_assert(sizeof(SherpaOnnxOfflineTtsConfig) == 456, "config abi");
_Static_assert(sizeof(SherpaOnnxGeneratedAudio) == 16, "audio abi");

typedef const SherpaOnnxOfflineTts *(*CreateFn)(const SherpaOnnxOfflineTtsConfig *);
typedef void (*DestroyFn)(const SherpaOnnxOfflineTts *);
typedef const SherpaOnnxGeneratedAudio *(*GenerateFn)(
    const SherpaOnnxOfflineTts *, const char *, int32_t, float);
typedef void (*DestroyAudioFn)(const SherpaOnnxGeneratedAudio *);
typedef int32_t (*WriteWaveFn)(const float *, int32_t, int32_t, const char *);

#ifdef _WIN32
static void *load_lib(const char *path) { return (void *)LoadLibraryA(path); }
static void *load_sym(void *lib, const char *name) {
    return (void *)GetProcAddress((HMODULE)lib, name);
}
static int read_fd(void *dst, size_t n) {
    char *out = dst;
    size_t got = 0;
    while (got < n) {
        DWORD chunk = 0;
        if (!ReadFile(GetStdHandle(STD_INPUT_HANDLE), out + got, (DWORD)(n - got), &chunk, NULL)) {
            return -1;
        }
        if (chunk == 0) {
            return got == 0 ? 0 : -1;
        }
        got += chunk;
    }
    return 1;
}
static int write_all(const char *bytes, size_t n) {
    size_t sent = 0;
    while (sent < n) {
        DWORD chunk = 0;
        if (!WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), bytes + sent, (DWORD)(n - sent), &chunk,
                       NULL) ||
            chunk == 0) {
            return -1;
        }
        sent += chunk;
    }
    return 0;
}
#else
static void *load_lib(const char *path) { return dlopen(path, RTLD_NOW | RTLD_GLOBAL); }
static void *load_sym(void *lib, const char *name) { return dlsym(lib, name); }
static int read_fd(void *dst, size_t n) {
    char *out = dst;
    size_t got = 0;
    while (got < n) {
        ssize_t chunk = read(STDIN_FILENO, out + got, n - got);
        if (chunk < 0) {
            if (errno == EINTR) {
                continue;
            }
            return -1;
        }
        if (chunk == 0) {
            return got == 0 ? 0 : -1;
        }
        got += (size_t)chunk;
    }
    return 1;
}
static int write_all(const char *bytes, size_t n) {
    size_t sent = 0;
    while (sent < n) {
        ssize_t chunk = write(STDOUT_FILENO, bytes + sent, n - sent);
        if (chunk < 0) {
            if (errno == EINTR) {
                continue;
            }
            return -1;
        }
        sent += (size_t)chunk;
    }
    return 0;
}
#endif

static int say(const char *text) { return write_all(text, strlen(text)); }

static int read_line(char *buf, size_t cap) {
    size_t n = 0;
    while (n + 1 < cap) {
        char ch = 0;
        int got = read_fd(&ch, 1);
        if (got <= 0) {
            return got;
        }
        if (ch == '\n') {
            buf[n] = '\0';
            return 1;
        }
        buf[n++] = ch;
    }
    return -1;
}

static const char *env_or(const char *name, const char *fallback) {
    const char *value = getenv(name);
    return (value != NULL && value[0] != '\0') ? value : fallback;
}

static int env_int(const char *name, int fallback) {
    const char *value = getenv(name);
    char *end = NULL;
    long parsed;
    if (value == NULL || value[0] == '\0') {
        return fallback;
    }
    parsed = strtol(value, &end, 10);
    if (end == value || *end != '\0' || parsed < 1 || parsed > 256) {
        return fallback;
    }
    return (int)parsed;
}

int main(void) {
    const char *lib_dir = getenv("SOVRA_TTS_LIB_DIR");
    const char *lib_path = getenv("SOVRA_TTS_LIB");
    char onnx_path[4096];
    void *onnx = NULL;
    void *lib;
    CreateFn create;
    DestroyFn destroy;
    GenerateFn generate;
    DestroyAudioFn destroy_audio;
    WriteWaveFn write_wave;
    SherpaOnnxOfflineTtsConfig config;
    const SherpaOnnxOfflineTts *tts;

    if (lib_dir == NULL || lib_path == NULL || getenv("SOVRA_TTS_MODEL") == NULL ||
        getenv("SOVRA_TTS_VOICES") == NULL || getenv("SOVRA_TTS_TOKENS") == NULL) {
        return 1;
    }
#ifdef _WIN32
    snprintf(onnx_path, sizeof(onnx_path), "%s\\onnxruntime.dll", lib_dir);
#else
#if defined(__APPLE__)
    snprintf(onnx_path, sizeof(onnx_path), "%s/libonnxruntime.dylib", lib_dir);
#else
    snprintf(onnx_path, sizeof(onnx_path), "%s/libonnxruntime.so", lib_dir);
#endif
#endif
    onnx = load_lib(onnx_path);
    lib = load_lib(lib_path);
    if (lib == NULL) {
        return 1;
    }
    create = (CreateFn)load_sym(lib, "SherpaOnnxCreateOfflineTts");
    destroy = (DestroyFn)load_sym(lib, "SherpaOnnxDestroyOfflineTts");
    generate = (GenerateFn)load_sym(lib, "SherpaOnnxOfflineTtsGenerate");
    destroy_audio = (DestroyAudioFn)load_sym(lib, "SherpaOnnxDestroyOfflineTtsGeneratedAudio");
    write_wave = (WriteWaveFn)load_sym(lib, "SherpaOnnxWriteWave");
    if (create == NULL || destroy == NULL || generate == NULL || destroy_audio == NULL ||
        write_wave == NULL) {
        return 1;
    }

    memset(&config, 0, sizeof(config));
    config.model.kokoro.model = getenv("SOVRA_TTS_MODEL");
    config.model.kokoro.voices = getenv("SOVRA_TTS_VOICES");
    config.model.kokoro.tokens = getenv("SOVRA_TTS_TOKENS");
    config.model.kokoro.lexicon = env_or("SOVRA_TTS_LEXICON", "");
    /* Generate's speed is per request. Keep the model scale neutral. */
    config.model.kokoro.length_scale = 1.0f;
    config.model.num_threads = env_int("SOVRA_TTS_THREADS", 2);
    config.model.provider = "cpu";
    config.max_num_sentences = 128;
    config.silence_scale = 0.2f;
    tts = create(&config);
    if (tts == NULL) {
        return 1;
    }
    if (say("READY 2\n") != 0) {
        destroy(tts);
        return 1;
    }
    (void)onnx;

    for (;;) {
        char header[128];
        char wave[4096];
        char *text = NULL;
        unsigned long speed_percent = 100;
        unsigned long length = 0;
        unsigned long sid;
        char *speed_end = NULL;
        char *length_end = NULL;
        char *sid_end = NULL;
        const SherpaOnnxGeneratedAudio *audio;
        float speed;
        int line = read_line(header, sizeof(header));
        if (line == 0) {
            break;
        }
        if (line < 0) {
            say("ERR\n");
            break;
        }
        if (strcmp(header, "QUIT") == 0) {
            break;
        }
        if (strncmp(header, "SYNTH ", 6) != 0) {
            say("ERR\n");
            continue;
        }
        speed_percent = strtoul(header + 6, &speed_end, 10);
        if (speed_end == header + 6 || *speed_end != ' ') {
            say("ERR\n");
            continue;
        }
        sid = strtoul(speed_end + 1, &sid_end, 10);
        if (sid_end == speed_end + 1 || *sid_end != ' ' || sid > 53) {
            say("ERR\n");
            continue;
        }
        length = strtoul(sid_end + 1, &length_end, 10);
        if (length_end == sid_end + 1 || *length_end != '\0' || length > 200000) {
            say("ERR\n");
            continue;
        }
        if (read_line(wave, sizeof(wave)) <= 0 || wave[0] == '\0') {
            say("ERR\n");
            break;
        }
        text = (char *)calloc(length + 1, 1);
        if (text == NULL || (length > 0 && read_fd(text, (size_t)length) <= 0)) {
            free(text);
            say("ERR\n");
            break;
        }
        if (speed_percent < 75) {
            speed_percent = 75;
        } else if (speed_percent > 150) {
            speed_percent = 150;
        }
        /* SherpaOnnxOfflineTtsGenerate: values above 1 are faster. */
        speed = (float)speed_percent / 100.0f;
        audio = generate(tts, text, (int)sid, speed);
        free(text);
        if (audio == NULL || audio->samples == NULL || audio->n <= 0 ||
            write_wave(audio->samples, audio->n, audio->sample_rate, wave) != 1) {
            if (audio != NULL) {
                destroy_audio(audio);
            }
            say("ERR\n");
            continue;
        }
        destroy_audio(audio);
        if (say("OK\n") != 0) {
            break;
        }
    }
    destroy(tts);
    return 0;
}
