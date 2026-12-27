/* Only public SDL calls. The harness controls focus, input and output scale. */
#include <SDL.h>
#include <stdio.h>
#include <string.h>
#include <assert.h>

static void draw(SDL_Window *w)
{
    SDL_Surface *s = SDL_GetWindowSurface(w);
    int x, y;
    assert(s);
    SDL_GetWindowSize(w, &x, &y);
    assert(!SDL_FillRect(s, NULL, SDL_MapRGB(s->format, 30, 100, 220)));
    assert(!SDL_UpdateWindowSurface(w));
    printf("frame %d %d %d %d\n", x, y, s->w, s->h);
}

static int multi(SDL_Window *first)
{
    SDL_Event e;
    SDL_Window *second = SDL_CreateWindow("Second", 240, 0, 96, 64, 0);
    SDL_Surface *s;
    assert(second);
    SDL_StopTextInput();
    SDL_StartTextInput();
    draw(first);
    s = SDL_GetWindowSurface(second);
    assert(s && s->w == 96 && s->h == 64);
    assert(!SDL_FillRect(s, NULL, SDL_MapRGB(s->format, 220, 100, 30)));
    assert(!SDL_UpdateWindowSurface(second));
    assert(!SDL_UpdateWindowSurface(first));
    puts("both");
    while (SDL_WaitEventTimeout(&e, 15000)) {
        if (e.type == SDL_QUIT) {
            SDL_Quit();
            return 0;
        }
        if (e.type == SDL_WINDOWEVENT && e.window.event == SDL_WINDOWEVENT_SIZE_CHANGED) {
            assert(e.window.windowID == SDL_GetWindowID(first));
            draw(first);
        } else if (e.type == SDL_MOUSEBUTTONDOWN) {
            SDL_Window *target = SDL_GetWindowFromID(e.button.windowID);
            assert(target && (target == first || target == second));
            printf("click %d %d %d\n", target == first ? 1 : 2, e.button.x, e.button.y);
        } else if (e.type == SDL_TEXTINPUT) {
            printf("text %d %s\n", e.text.windowID == SDL_GetWindowID(first) ? 1 : 2, e.text.text);
        } else if (e.type == SDL_KEYDOWN && e.key.keysym.sym == SDLK_ESCAPE) {
            if (!second) {
                assert(e.key.windowID == SDL_GetWindowID(first));
                SDL_DestroyWindow(first);
                SDL_Quit();
                puts("exit");
                return 0;
            }
            assert(e.key.windowID == SDL_GetWindowID(second));
            assert(SDL_GetWindowSurface(second) == s);
            assert(!SDL_UpdateWindowSurface(second));
            SDL_DestroyWindow(second);
            second = NULL;
            draw(first);
        }
    }
    return 2;
}

static int clipboard(int writer)
{
    const char *sample = "X12 Привет 🌍";
    SDL_Window *w = SDL_CreateWindow("Clipboard", writer ? 0 : 200, 0, 160, 100, 0);
    SDL_Event e;
    assert(w);
    draw(w);
    while (SDL_WaitEventTimeout(&e, 15000)) {
        if (e.type == SDL_QUIT) break;
        if (e.type != SDL_MOUSEBUTTONDOWN) continue;
        if (writer) {
            assert(!SDL_SetClipboardText(sample));
            puts("copied");
        } else {
            char *text;
            assert(SDL_HasClipboardText());
            text = SDL_GetClipboardText();
            assert(text && !strcmp(text, sample));
            SDL_free(text);
            assert(!SDL_SetClipboardText(""));
            assert(!SDL_HasClipboardText());
            puts("pasted");
            break;
        }
    }
    SDL_Quit();
    return 0;
}

int main(int argc, char **argv)
{
    SDL_Window *w;
    SDL_Event e;
    setbuf(stdout, NULL);
    if (SDL_Init(SDL_INIT_VIDEO)) {
        fprintf(stderr, "%s\n", SDL_GetError());
        return 1;
    }
    assert(!strcmp(SDL_GetCurrentVideoDriver(), "x12"));
    if (argc == 2 && !strcmp(argv[1], "copy")) return clipboard(1);
    if (argc == 2 && !strcmp(argv[1], "paste")) return clipboard(0);
    w = SDL_CreateWindow("Input", 0, 0, 160, 100, SDL_WINDOW_RESIZABLE | SDL_WINDOW_ALLOW_HIGHDPI);
    assert(w);
    if (argc == 2 && !strcmp(argv[1], "multi")) return multi(w);
    SDL_StartTextInput();
    draw(w);
    while (SDL_WaitEventTimeout(&e, 15000)) {
        switch (e.type) {
        case SDL_WINDOWEVENT:
            if (e.window.event == SDL_WINDOWEVENT_SIZE_CHANGED) draw(w);
            break;
        case SDL_MOUSEBUTTONDOWN:
            printf("click %d %d\n", e.button.x, e.button.y);
            break;
        case SDL_MOUSEBUTTONUP:
            printf("up %d %d\n", e.button.x, e.button.y);
            break;
        case SDL_MOUSEMOTION:
            if (e.motion.y == 22)
                printf("motion %d %d %d\n", e.motion.x, e.motion.y, !!(e.motion.state & SDL_BUTTON_LMASK));
            break;
        case SDL_MOUSEWHEEL:
            printf("wheel %d %d\n", e.wheel.x, e.wheel.y);
            break;
        case SDL_KEYUP:
            printf("released %d\n", e.key.keysym.scancode);
            break;
        case SDL_TEXTEDITING:
            printf("edit %s %d %d\n", e.edit.text, e.edit.start, e.edit.length);
            break;
        case SDL_TEXTINPUT:
            printf("commit %s\n", e.text.text);
            break;
        case SDL_KEYDOWN:
            if (e.key.keysym.sym == SDLK_ESCAPE) {
                SDL_StopTextInput();
                SDL_DestroyWindow(w);
                SDL_Quit();
                puts("exit");
                return 0;
            }
            printf("%s %d\n", e.key.repeat ? "repeat" : "key", e.key.keysym.scancode);
            break;
        }
    }
    return 2;
}
