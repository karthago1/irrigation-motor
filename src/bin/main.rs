#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]

use alloc::string::ToString;
use embassy_executor::Spawner;
use embassy_net::DhcpConfig;
use embassy_net::{tcp::TcpSocket, StackResources};
use embassy_time::{Duration, Timer};
use esp_backtrace as _;
use esp_hal::gpio::{Level, Output};
use esp_hal::timer::systimer::SystemTimer;
use esp_hal::timer::timg::TimerGroup;
use esp_hal::{clock::CpuClock, gpio::OutputConfig};
use esp_wifi::{
    wifi::{
        AccessPointInfo, ClientConfiguration, Configuration, ScanConfig, WifiController,
        WifiDevice, WifiError, WifiEvent, WifiState,
    },
    EspWifiController,
};
use irrigation_motor::motor::Motor;
use irrigation_motor::{communication_task, rt_task};
use log::info;
use static_cell::StaticCell;

extern crate alloc;

const SSID: &str = "Karthago";
const PASSWORD: &str = "Hola*100und1";
// const PASSWORD: &str = env!(PASSWORD);

// This creates a default app-descriptor required by the esp-idf bootloader.
// For more information see: <https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/app_image_format.html#application-description>
esp_bootloader_esp_idf::esp_app_desc!();

#[esp_hal_embassy::main]
async fn main(spawner: Spawner) {
    // generator version: 0.5.0
    esp_println::logger::init_logger_from_env();

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    esp_alloc::heap_allocator!(size: 64 * 1024);

    let timer0 = SystemTimer::new(peripherals.SYSTIMER);
    esp_hal_embassy::init(timer0.alarm0);

    info!("Embassy initialized!");

    let mut rng = esp_hal::rng::Rng::new(peripherals.RNG);
    let seed = rng.random() as u64;
    let timer1 = TimerGroup::new(peripherals.TIMG0);

    static WIFI_INIT: StaticCell<EspWifiController<'static>> = StaticCell::new();
    let wifi_init = WIFI_INIT.init(
        esp_wifi::init(timer1.timer0, rng).expect("Failed to initialize WIFI/BLE controller"),
    );

    let (wifi_controller, interface) = esp_wifi::wifi::new(wifi_init, peripherals.WIFI)
        .expect("Failed to initialize WIFI controller");

    // let mut rtc = esp_hal::rtc_cntl::Rtc::new(peripherals.LPWR);

    // Init network stack
    static RESOURCES: StaticCell<StackResources<3>> = StaticCell::new();

    let hostname = heapless::String::<32>::try_from("irrigation").unwrap();

    let mut dhcp = DhcpConfig::default();
    dhcp.hostname = Some(hostname);

    let (stack, runner) = embassy_net::new(
        interface.sta,
        // embassy_net::Config::dhcpv4(Default::default()),
        embassy_net::Config::dhcpv4(dhcp),
        RESOURCES.init(StackResources::new()),
        seed,
    );
    // info!("spaw net task");

    let _ = spawner.spawn(connection(wifi_controller /*, rtc*/));
    let _ = spawner.spawn(net_task(runner));

    loop {
        if stack.is_link_up() {
            break;
        }
        Timer::after(Duration::from_millis(500)).await;
    }
    info!("wait for IP Address");
    stack.wait_config_up().await;
    // spawn_rt_tasks(&spawner);
    //
    let motor = Motor::new(
        Output::new(peripherals.GPIO1, Level::Low, OutputConfig::default()),
        Output::new(peripherals.GPIO3, Level::High, OutputConfig::default()),
        Output::new(peripherals.GPIO2, Level::Low, OutputConfig::default()),
        Output::new(peripherals.GPIO0, Level::Low, OutputConfig::default()),
    );

    spawner.must_spawn(rt_task(motor));

    let mut rx_buffer = [0; 4096];
    let mut tx_buffer = [0; 4096];
    let mut buf = [0; 4096];

    loop {
        info!("IP: {:?}", stack.config_v4());
        let mut tcp = TcpSocket::new(stack, &mut rx_buffer, &mut tx_buffer);
        if let Err(err) = tcp.accept(50000).await {
            log::warn!("Accept error: {err:?}");
        }
        info!("Connection from {:?}", tcp.remote_endpoint());

        loop {
            let n = match tcp.read(&mut buf).await {
                Ok(0) => {
                    break;
                }
                Ok(n) => n,
                Err(e) => {
                    log::warn!("{:?}", e);
                    break;
                }
            };

            info!("received size {n}");
            match communication_task(&buf[..n])
                .await
                .map(|res| serde_json::to_vec(&res))
            {
                Ok(Ok(res)) => match tcp.write(&res).await {
                    Ok(size) => {
                        if size != res.len() {
                            log::error!("TCP sent packet is smaller ({size} != {})", res.len())
                        }
                    }
                    Err(err) => log::error!("Failed to send a tcp packet: {err:?}"),
                },
                Err(err) => log::error!("Communication error {err:?}"),
                Ok(Err(err)) => log::error!("serde error {err:?}"),
            }
        }
    }

    // for inspiration have a look at the examples at https://github.com/esp-rs/esp-hal/tree/esp-hal-v1.0.0-rc.0/examples/src/bin
}

#[embassy_executor::task]
async fn net_task(mut runner: embassy_net::Runner<'static, WifiDevice<'static>>) -> ! {
    runner.run().await
}

async fn scan_wifi(
    ssid: &str,
    controller: &mut WifiController<'static>,
) -> Result<AccessPointInfo, WifiError> {
    let client_config = Configuration::Client(ClientConfiguration::default());
    controller.set_configuration(&client_config)?;
    info!("Starting wifi for scanning");
    controller.start_async().await?;
    loop {
        info!("scanning...");
        Timer::after(Duration::from_secs(1)).await;
        let aps = controller
            .scan_with_config_async(ScanConfig {
                ssid: Some(ssid),
                show_hidden: true,
                ..Default::default()
            })
            .await?;

        let ap = aps.into_iter().find(|ap| ap.ssid == ssid);
        if let Some(ap) = ap {
            return Ok(ap);
        }
    }
}

#[embassy_executor::task]
async fn connection(
    mut controller: WifiController<'static>,
    // mut rtc: esp_hal::rtc_cntl::Rtc<'static>,
) {
    info!("start connection task");
    info!("Device capabilities: {:?}", controller.capabilities());

    let ap = scan_wifi(SSID, &mut controller)
        .await
        .expect("failed to scan");
    let client_config = Configuration::Client(ClientConfiguration {
        ssid: ap.ssid,
        password: PASSWORD.to_string(),
        auth_method: ap.auth_method.unwrap_or_default(),
        ..Default::default()
    });
    controller.set_configuration(&client_config).unwrap();
    loop {
        match esp_wifi::wifi::wifi_state() {
            WifiState::StaStarted | WifiState::StaDisconnected => {
                info!("connecting wifi");
                match controller.connect_async().await {
                    Ok(_) => {
                        info!("Wifi connected!");
                        // wait until we're no longer connected
                        controller.wait_for_event(WifiEvent::StaDisconnected).await;
                        info!("STA disconnected");
                    }
                    Err(e) => {
                        info!("Failed to connect to wifi: {e:?}");
                        Timer::after(Duration::from_millis(5000)).await
                    }
                }
            }
            _ => {}
        }
    }
}
