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

int main(void)
{
    SDL_Window *w;
    SDL_Event e;
    setbuf(stdout, NULL);
    if (SDL_Init(SDL_INIT_VIDEO)) {
        fprintf(stderr, "%s\n", SDL_GetError());
        return 1;
    }
    assert(!strcmp(SDL_GetCurrentVideoDriver(), "x12"));
    w = SDL_CreateWindow("Input", 0, 0, 160, 100, SDL_WINDOW_RESIZABLE | SDL_WINDOW_ALLOW_HIGHDPI);
    assert(w);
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
            printf("key %d\n", e.key.keysym.scancode);
            break;
        }
    }
    return 2;
}
