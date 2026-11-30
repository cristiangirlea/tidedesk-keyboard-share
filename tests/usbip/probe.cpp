// Receive only the USB/IP fixture's fixed test markers. Exit status is the test result.
#include <windows.h>
#include <cwchar>
static bool down, up, movement, desktopMovement, handoff;
static LRESULT CALLBACK observeMouse(int code, WPARAM message, LPARAM event) {
    if (handoff && code == HC_ACTION && message == WM_MOUSEMOVE) {
        auto *mouse = reinterpret_cast<const MSLLHOOKSTRUCT*>(event);
        if ((mouse->flags & LLMHF_INJECTED) && mouse->dwExtraInfo == 0x544b5334) {
            desktopMovement = true;
            if (movement) PostQuitMessage(0);
        }
    }
    return CallNextHookEx(nullptr, code, message, event);
}

static LRESULT CALLBACK windowProc(HWND window, UINT message, WPARAM wp, LPARAM lp) {
    if (message == WM_TIMER) { PostQuitMessage(1); return 0; }
    if (message == WM_INPUT) {
        RAWINPUT data{};
        UINT size=sizeof(data);
        if (GetRawInputData(reinterpret_cast<HRAWINPUT>(lp),RID_INPUT,&data,&size,sizeof(RAWINPUTHEADER)) != static_cast<UINT>(-1)) {
            wchar_t name[512]{};
            UINT length=512;
            if (GetRawInputDeviceInfoW(data.header.hDevice,RIDI_DEVICENAME,name,&length) != static_cast<UINT>(-1) &&
                wcsstr(name,L"VID_FFFF&PID_4B54")) {
                if(data.header.dwType==RIM_TYPEKEYBOARD && data.data.keyboard.VKey==VK_F24) {
                    if(data.data.keyboard.Flags & RI_KEY_BREAK) up=down; else down=true;
                }
                if(data.header.dwType==RIM_TYPEMOUSE && data.data.mouse.lLastX==11 && data.data.mouse.lLastY==0) movement=true;
                if(movement && (handoff ? desktopMovement : (down && up))) PostQuitMessage(0);
            }
        }
    }
    return DefWindowProcW(window,message,wp,lp);
}
int WINAPI wWinMain(HINSTANCE instance,HINSTANCE,LPWSTR args,int) {
    handoff = wcscmp(args, L"--handoff") == 0;
    if (handoff && !SetWindowsHookExW(WH_MOUSE_LL,observeMouse,instance,0)) return 2;
    WNDCLASSW cls{};cls.hInstance=instance;cls.lpfnWndProc=windowProc;cls.lpszClassName=L"TideDeskUsbipProbe";
    if(!RegisterClassW(&cls)) return 2;
    HWND window=CreateWindowW(cls.lpszClassName,L"",0,0,0,0,0,HWND_MESSAGE,nullptr,instance,nullptr);
    if(!window) return 2;
    RAWINPUTDEVICE devices[]={{1,6,RIDEV_INPUTSINK,window},{1,2,RIDEV_INPUTSINK,window}};
    if(!RegisterRawInputDevices(devices,2,sizeof(devices[0])) || !SetTimer(window,1,25000,nullptr)) return 2;
    MSG msg{};while(GetMessageW(&msg,nullptr,0,0)>0){DispatchMessageW(&msg);}
    return static_cast<int>(msg.wParam);
}
